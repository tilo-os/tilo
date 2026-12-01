//! Where the broker's thread spends its time: every message it answers is counted by its kind,
//! with the time it held the thread, and about once a minute the broker says what it handled. A
//! single message that holds the thread long is named as it is answered. A device the broker
//! spins on cannot always be profiled; this says which message spins it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

/// How often the broker says what it handled, while it handles anything.
const SAID_EVERY: Duration = Duration::from_secs(60);

/// How long one message may hold the broker's thread before it is named on its own.
const SLOW_MESSAGE: Duration = Duration::from_millis(50);

/// The most kinds counted apart in one minute: what an endpoint names past them is counted as
/// one, so a stream of made-up names cannot grow the count.
const MOST_KINDS: usize = 64;

/// The longest name of a kind kept.
const LONGEST_NAME: usize = 40;

/// What the broker answered of one kind: how many, and how long they held its thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Tally {
    pub(super) count: u64,
    pub(super) busy: Duration,
}

/// What the broker answered since it last said so.
#[derive(Debug)]
pub(super) struct Load {
    since: Instant,
    kinds: BTreeMap<String, Tally>,
}

impl Load {
    pub(super) const fn new(since: Instant) -> Self {
        Self {
            since,
            kinds: BTreeMap::new(),
        }
    }

    /// Count one message of `kind` that held the thread for `busy`, answered at `now`. Once a
    /// minute passed since the last, what was handled over it, and how long that was, to say;
    /// the count starts again.
    pub(super) fn noted(
        &mut self,
        kind: &str,
        busy: Duration,
        now: Instant,
    ) -> Option<(Duration, String)> {
        let kind = if self.kinds.contains_key(kind) || self.kinds.len() < MOST_KINDS {
            kind
        } else {
            "other"
        };
        let tally = match self.kinds.get_mut(kind) {
            Some(tally) => tally,
            None => self.kinds.entry(kind.to_owned()).or_default(),
        };
        tally.count = tally.count.saturating_add(1);
        tally.busy = tally.busy.saturating_add(busy);
        let over = now.saturating_duration_since(self.since);
        if over < SAID_EVERY {
            return None;
        }
        let said = self.summary();
        self.kinds.clear();
        self.since = now;
        Some((over, said))
    }

    /// Each kind handled, the longest held first: `store RecordChanges 1200 in 3400 ms`.
    fn summary(&self) -> String {
        let mut kinds: Vec<_> = self.kinds.iter().collect();
        kinds.sort_by(|a, b| b.1.busy.cmp(&a.1.busy).then_with(|| a.0.cmp(b.0)));
        let mut said = String::new();
        for (kind, tally) in kinds {
            if !said.is_empty() {
                said.push_str("; ");
            }
            let _ = write!(
                said,
                "{kind} {} in {} ms",
                tally.count,
                tally.busy.as_millis()
            );
        }
        said
    }
}

thread_local! {
    /// The broker's thread's count; one per thread that answers messages.
    static LOAD: RefCell<Option<Load>> = const { RefCell::new(None) };
}

/// Count one message of `kind` that held this thread for `busy`, and say what this thread
/// handled once a minute passed.
pub(super) fn noted(kind: &str, busy: Duration) {
    if busy >= SLOW_MESSAGE {
        tracing::info!(
            kind,
            busy_ms = busy.as_millis(),
            "the broker: one message held its thread long"
        );
    }
    let now = tilo_clock::now();
    let said = LOAD.with(|load| {
        load.borrow_mut()
            .get_or_insert_with(|| Load::new(now))
            .noted(kind, busy, now)
    });
    if let Some((over, handled)) = said {
        tracing::info!(
            over_s = over.as_secs(),
            %handled,
            "the broker: what it handled, and how long each kind held its thread"
        );
    }
}

/// [`noted`]: one message of `kind` that held this thread from `began` until now.
pub(super) fn noted_since(kind: &str, began: Instant) {
    noted(kind, tilo_clock::now().saturating_duration_since(began));
}

/// `work`, counted as one message of `kind`.
pub(super) fn counted<R>(kind: &str, work: impl FnOnce() -> R) -> R {
    let began = tilo_clock::now();
    let done = work();
    noted_since(kind, began);
    done
}

/// `answer`, counted once it is answered as one message of `kind`: the time each of its polls
/// held this thread, beside `before`, the time taken to start it.
#[expect(
    clippy::future_not_send,
    reason = "a connection's answers run on the broker's `LocalSet`, which counts them"
)]
pub(super) async fn timed<T>(
    kind: String,
    before: Duration,
    mut answer: Pin<Box<dyn Future<Output = T>>>,
) -> T {
    let mut busy = before;
    let answered = std::future::poll_fn(|context| {
        let began = tilo_clock::now();
        let polled = answer.as_mut().poll(context);
        busy = busy.saturating_add(tilo_clock::now().saturating_duration_since(began));
        polled
    })
    .await;
    noted(&kind, busy);
    answered
}

/// The name of `value`'s variant as its `Debug` begins: `Launch` of `Launch(..)`. Only the
/// name is formatted, never what the variant carries.
pub(super) fn variant(value: &impl std::fmt::Debug) -> String {
    struct Name(String);
    impl std::fmt::Write for Name {
        fn write_str(&mut self, written: &str) -> std::fmt::Result {
            for c in written.chars() {
                if !(c.is_ascii_alphanumeric() || c == '_') || self.0.len() >= LONGEST_NAME {
                    return Err(std::fmt::Error);
                }
                self.0.push(c);
            }
            Ok(())
        }
    }
    let mut name = Name(String::new());
    let _ = write!(name, "{value:?}");
    name.0
}

/// The name of the store command `body` holds, as its JSON begins (`{"RecordChanges":` or
/// `"RecordSealed"`), without decoding the rest; `?` for a body that names none.
pub(super) fn store_command(body: &[u8]) -> String {
    let body = body.trim_ascii_start();
    let body = body.strip_prefix(b"{").unwrap_or(body).trim_ascii_start();
    let Some(named) = body.strip_prefix(b"\"") else {
        return "?".to_owned();
    };
    let end = named
        .iter()
        .take(LONGEST_NAME + 1)
        .position(|byte| *byte == b'"');
    match end.and_then(|end| named.get(..end)) {
        Some(name)
            if !name.is_empty()
                && name
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_') =>
        {
            name.iter().copied().map(char::from).collect()
        }
        _ => "?".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_of_messages_is_said_by_kind_the_longest_held_first() {
        let start = tilo_clock::now();
        let mut load = Load::new(start);
        let ms = Duration::from_millis;
        assert_eq!(load.noted("store RecordChanges", ms(3), start), None);
        assert_eq!(load.noted("store RecordChanges", ms(4), start), None);
        assert_eq!(load.noted("shell Workspaces", ms(1), start), None);
        let (over, said) = load
            .noted("store RecordChange", ms(10), start + SAID_EVERY)
            .expect("a minute passed");
        assert_eq!(over, SAID_EVERY);
        assert_eq!(
            said,
            "store RecordChange 1 in 10 ms; store RecordChanges 2 in 7 ms; shell Workspaces 1 in 1 ms"
        );
        // The count starts again.
        assert_eq!(
            load.noted("shell Workspaces", ms(1), start + SAID_EVERY),
            None
        );
        let (_, said) = load
            .noted("shell Workspaces", ms(1), start + SAID_EVERY + SAID_EVERY)
            .expect("another minute passed");
        assert_eq!(said, "shell Workspaces 2 in 2 ms");
    }

    #[test]
    fn kinds_past_the_most_are_counted_as_one() {
        let start = tilo_clock::now();
        let mut load = Load::new(start);
        for kind in 0..MOST_KINDS + 10 {
            load.noted(&format!("kind{kind}"), Duration::ZERO, start);
        }
        assert_eq!(load.kinds.len(), MOST_KINDS + 1);
        assert_eq!(load.kinds["other"].count, 10);
    }

    #[test]
    fn a_kind_is_named_without_what_it_carries() {
        #[derive(Debug)]
        #[allow(dead_code, reason = "only its Debug is read")]
        enum Call {
            Launch(String),
            Orders,
            Write { body: Vec<u8> },
        }
        assert_eq!(variant(&Call::Launch("x".repeat(1 << 20))), "Launch");
        assert_eq!(variant(&Call::Orders), "Orders");
        assert_eq!(variant(&Call::Write { body: vec![1; 9] }), "Write");
        assert_eq!(
            store_command(br#"{"RecordChanges":{"after":1}}"#),
            "RecordChanges"
        );
        assert_eq!(store_command(br#" "RecordSealed""#), "RecordSealed");
        assert_eq!(store_command(br#"{"a b":1}"#), "?");
        assert_eq!(store_command(b"[]"), "?");
    }
}

/// What the broker's `LocalSet` is doing, for a stall dump: which task it is polling, or the
/// turn itself. A set that does not park for seconds says here where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Running {
    /// The turn: ranking workers, taking its work, draining offloads.
    Turn = 1,
    /// Waiting in the turn's select for the next wake.
    Select = 2,
    /// Answering one connection's frames.
    Connection = 3,
    /// Writing a connection's frames to its endpoint.
    Wire = 4,
    /// Following a subscription's feed.
    Pump = 5,
    /// Answering one of a shell's calls.
    ShellCall = 6,
    /// Answering an ask of an application's action directory.
    DirectoryAsk = 7,
    /// Running an invocation an app offloaded to another device.
    Offload = 8,
    /// Serving a worker the host admitted.
    Worker = 9,
}

impl Running {
    fn name(self) -> &'static str {
        match self {
            Self::Turn => "the turn",
            Self::Select => "the turn's select",
            Self::Connection => "a connection",
            Self::Wire => "a connection's frames",
            Self::Pump => "a subscription's feed",
            Self::ShellCall => "a shell's call",
            Self::DirectoryAsk => "an action directory ask",
            Self::Offload => "an offloaded invocation",
            Self::Worker => "an admitted worker",
        }
    }

    fn of(value: u8) -> &'static str {
        match value {
            1 => Self::Turn.name(),
            2 => Self::Select.name(),
            3 => Self::Connection.name(),
            4 => Self::Wire.name(),
            5 => Self::Pump.name(),
            6 => Self::ShellCall.name(),
            7 => Self::DirectoryAsk.name(),
            8 => Self::Offload.name(),
            9 => Self::Worker.name(),
            _ => "nowhere it knows",
        }
    }
}

/// What the broker's `LocalSet` last polled, on its own thread.
static RUNNING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Say that the broker's `LocalSet` is running `running` from now.
pub(super) fn noting(running: Running) {
    RUNNING.store(running as u8, std::sync::atomic::Ordering::Relaxed);
}

/// What the broker's `LocalSet` is running now, as a stall dump reads it.
pub(super) fn running() -> &'static str {
    Running::of(RUNNING.load(std::sync::atomic::Ordering::Relaxed))
}

/// [`running`]'s future: polls `inner`, saying so each time.
pub(super) struct Named<F> {
    running: Running,
    inner: Pin<Box<F>>,
}

impl<F: Future> Future for Named<F> {
    type Output = F::Output;

    fn poll(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<F::Output> {
        let this = self.get_mut();
        noting(this.running);
        this.inner.as_mut().poll(context)
    }
}

/// `inner`, polled as `running`.
pub(super) fn named<F: Future>(running: Running, inner: F) -> Named<F> {
    Named {
        running,
        inner: Box::pin(inner),
    }
}
