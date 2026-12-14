//! Instrumentation for the capture budget tests. Only these need to intercept the
//! requests from the page painter to Chromium, or hold back a snapshot's answer.

use super::{pause, picture};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use tilo_process_services::time::{Duration, Instant, now};
use tilo_webview::{FrameSlot, KeyModifiers, SharedEngine, WebViewCommand, WebViewEvent};

/// What wakes the app's loop.
type Waker = Arc<dyn Fn() + Send + Sync>;

/// What a page cost its engine so far.
#[derive(Default)]
struct Counts {
    /// When each capture the engine has not answered was asked, by its request.
    asked_at: HashMap<u32, Instant>,
    /// Captures of the page's layout the engine was asked for.
    asked: usize,
    /// Captures whose answer reached the app.
    answered: usize,
    /// How long each answered capture took, in milliseconds, in the order they were answered.
    took: Vec<u128>,
    /// What the engine was asked beside its captures: what fields show and what class of face
    /// it sets a family list in.
    asks: usize,
    /// Pictures the engine painted since the share was watched: each is a change of the page
    /// that may ask for one capture more.
    pictures: usize,
    /// Where the newest picture seen is.
    picture: usize,
    /// The engine's answers that wait, in its order, each with when it is let through.
    held: VecDeque<(Instant, WebViewEvent)>,
}

impl Counts {
    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "asked": self.asked,
            "answered": self.answered,
            "took_ms": self.took,
            "slowest_ms": self.took.iter().max(),
            "asks": self.asks,
            "pictures": self.pictures,
        })
    }
}

/// The engine as the share's capture reaches it, with what the page costs it counted, and
/// where asked answering as an engine does whose captures take `slow`.
pub(super) struct Counted {
    native: SharedEngine,
    slow: Duration,
    waker: Mutex<Option<Waker>>,
    counts: Mutex<Counts>,
}

impl Counted {
    pub(super) fn over(native: SharedEngine, slow: Duration) -> Arc<Self> {
        Arc::new(Self {
            native,
            slow,
            waker: Mutex::new(None),
            counts: Mutex::new(Counts::default()),
        })
    }

    pub(super) fn report(&self) -> serde_json::Value {
        self.counts().json()
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.counts.lock().expect("the counts")
    }

    /// The share is watched from here: the pictures painted before it ask for no capture.
    pub(super) fn watched(&self) {
        let picture = picture(&self.native);
        let mut counts = self.counts();
        counts.pictures = 0;
        counts.picture = picture;
    }

    /// Wake the app's loop when an answer held until `due` is let through.
    #[allow(
        clippy::disallowed_methods,
        reason = "standalone probe: a held answer wakes the loop as the engine's own thread would, with no UI event loop to ask for the wake"
    )]
    fn wake_at(&self, due: Instant) {
        let Some(waker) = self.waker.lock().expect("the waker").clone() else {
            return;
        };
        let wait = due.saturating_duration_since(now());
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            waker();
        });
    }
}

impl tilo_webview::WebViewEngine for Counted {
    fn set_visible(&self, visible: bool) {
        self.native.set_visible(visible);
    }
    fn set_modifiers(&self, modifiers: KeyModifiers) {
        self.native.set_modifiers(modifiers);
    }
    fn send(&self, command: WebViewCommand) {
        {
            let mut counts = self.counts();
            match &command {
                WebViewCommand::PaintCapture { request_id } => {
                    counts.asked = counts.asked.saturating_add(1);
                    counts.asked_at.insert(*request_id, now());
                }
                WebViewCommand::PaintShown { .. } => {
                    counts.asks = counts.asks.saturating_add(1);
                }
                _ => {}
            }
        }
        self.native.send(command);
    }
    fn frames(&self) -> FrameSlot {
        // Seen as often as the share's capture looks for a new picture, so none it sees is
        // missed here.
        let picture = picture(&self.native);
        let mut counts = self.counts();
        if picture != counts.picture {
            counts.picture = picture;
            counts.pictures = counts.pictures.saturating_add(1);
        }
        drop(counts);
        self.native.frames()
    }
    fn drain_events(&self) -> Vec<WebViewEvent> {
        let now = now();
        let mut out = Vec::new();
        let mut wake = None;
        let mut counts = self.counts();
        let let_through = |counts: &mut Counts, out: &mut Vec<WebViewEvent>| {
            while counts.held.front().is_some_and(|(due, _)| *due <= now) {
                let Some((_, event)) = counts.held.pop_front() else {
                    break;
                };
                if let WebViewEvent::PaintSnapshot { request_id, .. } = &event
                    && let Some(asked) = counts.asked_at.remove(request_id)
                {
                    counts.answered = counts.answered.saturating_add(1);
                    counts
                        .took
                        .push(now.saturating_duration_since(asked).as_millis());
                }
                out.push(event);
            }
        };
        for event in self.native.drain_events() {
            if !matches!(
                event,
                WebViewEvent::PaintSnapshot { .. }
                    | WebViewEvent::PaintShown { .. }
                    | WebViewEvent::PaintResource { .. }
            ) {
                out.push(event);
                continue;
            }
            // No answer overtakes one the engine gave before it.
            let mut due = counts.held.back().map_or(now, |(due, _)| *due);
            if let WebViewEvent::PaintSnapshot { request_id, .. } = &event
                && let Some(asked) = counts.asked_at.get(request_id)
                && let Some(slow) = asked.checked_add(self.slow)
            {
                due = due.max(slow);
            }
            if due > now {
                wake = Some(due);
            }
            counts.held.push_back((due, event));
            let_through(&mut counts, &mut out);
        }
        let_through(&mut counts, &mut out);
        drop(counts);
        if let Some(due) = wake {
            self.wake_at(due);
        }
        out
    }
    fn request_close(&self) -> bool {
        self.native.request_close()
    }
    fn drain_download_events(&self) -> Vec<WebViewEvent> {
        self.native.drain_download_events()
    }
    fn set_waker(&self, waker: Box<dyn Fn() + Send + Sync>) {
        let waker: Waker = Arc::from(waker);
        *self.waker.lock().expect("the waker") = Some(Arc::clone(&waker));
        self.native.set_waker(Box::new(move || waker()));
    }
    fn wrapped(&self) -> Option<&SharedEngine> {
        Some(&self.native)
    }
}

/// Which of two asks the engine answers first: a capture of the page's layout and, straight
/// behind it, the class of face it sets one family in, which costs it next to nothing. An
/// engine that answers in the order it is asked says the capture first however long the page
/// takes it, which is what tells an engine still at work on a capture from one that lost the
/// request. Asked of the engine itself once nothing else is.
pub(super) fn order(native: &SharedEngine) -> serde_json::Value {
    const CAPTURE: u32 = 0x7fff_ffe0;
    const SMALL: u32 = 0x7fff_ffe1;
    let since = now();
    native.send(WebViewCommand::PaintCapture {
        request_id: CAPTURE,
    });
    native.send(WebViewCommand::PaintShown {
        request_id: SMALL,
        nodes: Vec::new(),
        families: vec!["serif".to_owned()],
    });
    let deadline = since
        .checked_add(Duration::from_secs(60))
        .expect("a bounded wait");
    let (mut capture_ms, mut small_ms, mut first) = (None, None, None);
    while (capture_ms.is_none() || small_ms.is_none()) && now() < deadline {
        for event in native.drain_events() {
            let waited = now().saturating_duration_since(since).as_millis();
            match event {
                WebViewEvent::PaintSnapshot {
                    request_id: CAPTURE,
                    ..
                } => {
                    capture_ms.get_or_insert(waited);
                    first.get_or_insert("capture");
                }
                WebViewEvent::PaintShown {
                    request_id: SMALL, ..
                }
                | WebViewEvent::PaintSnapshot {
                    request_id: SMALL, ..
                } => {
                    small_ms.get_or_insert(waited);
                    first.get_or_insert("small");
                }
                _ => {}
            }
        }
        pause();
    }
    serde_json::json!({"first": first, "capture_ms": capture_ms, "small_ms": small_ms})
}

/// The engine's own layout snapshot of the page, asked of the engine itself once nothing else
/// is: the share's capture keeps its snapshots to itself. `None` when the engine hands none
/// over within ten seconds.
pub(super) fn snapshot(native: &SharedEngine) -> Option<String> {
    const REQUEST: u32 = 0x7fff_fff0;
    native.send(WebViewCommand::PaintCapture {
        request_id: REQUEST,
    });
    let deadline = now()
        .checked_add(Duration::from_secs(10))
        .expect("a bounded wait");
    while now() < deadline {
        for event in native.drain_events() {
            if let WebViewEvent::PaintSnapshot {
                request_id: REQUEST,
                snapshot: Some(snapshot),
            } = event
            {
                return Some(snapshot);
            }
        }
        pause();
    }
    None
}
