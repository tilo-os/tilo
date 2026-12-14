//! Browser's view of a real Chromium page, with a session asking for a live page.
//!
//! `page_share.py` starts this probe with a disposable profile and one JSON request.
//! Draw the view on each engine wake, sync on its deadlines, then read the outbox
//! a viewer gets through the session. No desktop, display server or user data.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a malformed fixture or missing result must fail the probe"
)]

mod capture;
mod received;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cosmic_text::{FontSystem, fontdb};
use serde_json::{Value, json};
use tilo_process_services::time::{Duration, UNIX_EPOCH, now, wall};
use tilo_ui_base::Widget;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_model::widget::WebView;
use tilo_ui_webview::paint;
use tilo_webview::{SharedEngine, WebViewCommand, WebViewEvent};
use vello::Scene;
use vello::kurbo::{Affine, Rect};

use capture::Counted;
use received::Handed;

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent switches in the probe protocol"
)]
struct Asked {
    url: String,
    viewport: (u32, u32),
    within_ms: u64,
    expected: Vec<String>,
    has: Vec<String>,
    watched_before_load: bool,
    private: bool,
    count_captures: bool,
    slow_capture_ms: u64,
    changes: usize,
    still_ms: u64,
    settle_ms: u64,
    scroll: bool,
    items: bool,
    focus: bool,
    zoom: Option<f64>,
    snapshot: Option<String>,
    order: bool,
}

#[allow(
    clippy::disallowed_methods,
    reason = "standalone probe polls its engine in bounded 10 ms waits without a UI event loop"
)]
fn pause() {
    std::thread::sleep(Duration::from_millis(10));
}

/// The web view of a window, and what a frame of it is drawn with.
struct Window {
    view: WebView,
    /// The document the window syncs its tree against.
    state: tilo_ui_model::State,
    text: TextRenderer,
    theme: Theme,
    presence: PresenceCtx,
}

impl Window {
    /// A window whose page fills `viewport`, in logical pixels at scale one.
    fn showing(engine: &SharedEngine, viewport: (u32, u32)) -> Self {
        let mut view = WebView::new(engine.clone());
        view.set_viewport(
            Rect::new(0.0, 0.0, f64::from(viewport.0), f64::from(viewport.1)),
            1.0,
        );
        Self {
            view,
            state: tilo_ui_model::State::new(),
            // The local view paints Chromium's pixels and sets no text itself.
            text: TextRenderer::with_font_system(FontSystem::new_with_locale_and_db(
                "en-US".to_owned(),
                fontdb::Database::new(),
            )),
            theme: Theme::dark(),
            presence: PresenceCtx::empty(),
        }
    }

    /// Draw one frame of the view, as a window's redraw does.
    fn draw(&mut self) {
        let mut scene = Scene::new();
        self.view.draw_child(
            &mut scene,
            Affine::IDENTITY,
            &mut self.text,
            &self.theme,
            &self.presence.draw_env(),
        );
    }

    /// Whether the view requests another frame.
    fn due(&self) -> bool {
        self.view.needs_redraw() || self.view.needs_animation_frame()
    }

    /// Sync the view, as the runner's state pass syncs the window's tree.
    fn sync(&mut self) {
        let root = self.state.root.clone();
        self.view.sync(&self.state.doc, &root);
    }

    /// Whether the wake time the view asked for has come.
    fn wake_due(&self) -> bool {
        self.view
            .next_wake_deadline()
            .is_some_and(|due| due <= now())
    }
}

/// Load the page, drawing the view as a window with a loading page does.
fn load(window: &mut Window, engine: &SharedEngine, url: &str, handed: &mut Handed) {
    engine.send(WebViewCommand::Navigate(url.to_owned()));
    let deadline = now()
        .checked_add(Duration::from_secs(30))
        .expect("a bounded load");
    loop {
        window.draw();
        let loaded = engine.drain_events().iter().any(|event| {
            matches!(
                event,
                WebViewEvent::LoadFinished | WebViewEvent::LoadFinishedAt { .. }
            )
        });
        handed.take();
        if loaded {
            return;
        }
        assert!(now() < deadline, "the page did not load");
        pause();
    }
}

/// Draw once for the session's request, then run the event loop until a
/// whole frame containing the expected text arrives or the deadline passes.
fn watch(turning: &mut Loop<'_>, asked: &Asked) -> (Option<u128>, u32) {
    let since = now();
    turning.window.draw();
    let mut frames = 1_u32;
    loop {
        let waited = now().saturating_duration_since(since);
        turning.handed.take();
        if turning.handed.receiver.frame().is_some()
            && turning.handed.missing(&asked.expected).is_empty()
        {
            return (Some(waited.as_millis()), frames);
        }
        if waited >= Duration::from_millis(asked.within_ms) || turning.handed.too_large.is_some() {
            return (None, frames);
        }
        frames = frames.saturating_add(u32::from(turning.turn()));
    }
}

/// The runner takes the engine's events and draws on each wake.
struct Loop<'a> {
    window: &'a mut Window,
    engine: &'a SharedEngine,
    handed: &'a mut Handed,
    wakes: &'a AtomicUsize,
    /// The wakes already served.
    served: usize,
    /// The local page's acknowledgement of the wheel, even while nobody is watching.
    title: String,
}

/// What one stretch of the loop cost.
#[derive(Default, serde::Serialize)]
struct Cost {
    turns: u32,
    /// How often the engine woke the loop.
    wakes: usize,
    /// Frames drawn, one for each turn the engine woke.
    frames: u32,
    /// Turns on which the view said it wanted a frame, which a host that asks it would draw.
    view_asks: u32,
    /// Payloads handed over meanwhile.
    payloads: usize,
    /// Pictures the engine painted meanwhile.
    pictures: u32,
}

fn picture(engine: &SharedEngine) -> usize {
    engine
        .frames()
        .lock()
        .expect("the picture slot")
        .as_ref()
        .map_or(0, |frame| Arc::as_ptr(&frame.rgba) as usize)
}

impl Loop<'_> {
    /// Process wakes and deadlines. Returns whether the engine woke us to draw.
    fn turn(&mut self) -> bool {
        pause();
        let wakes = self.wakes.load(Ordering::Relaxed);
        let woken = wakes != self.served;
        if woken || self.window.wake_due() {
            for event in self.engine.drain_events() {
                if let WebViewEvent::TitleChanged(title) = event {
                    self.title = title;
                }
            }
            self.window.sync();
        }
        if woken {
            self.served = wakes;
            self.window.draw();
        }
        self.handed.take();
        woken
    }

    /// Turn for `time`, counting what it cost.
    fn run(&mut self, time: Duration) -> Cost {
        let since = now();
        let wakes = self.wakes.load(Ordering::Relaxed);
        let payloads = self.handed.payloads;
        let mut previous = picture(self.engine);
        let mut cost = Cost::default();
        while now().saturating_duration_since(since) < time {
            cost.view_asks = cost.view_asks.saturating_add(u32::from(self.window.due()));
            cost.frames = cost.frames.saturating_add(u32::from(self.turn()));
            cost.turns = cost.turns.saturating_add(1);
            let current = picture(self.engine);
            cost.pictures = cost.pictures.saturating_add(u32::from(current != previous));
            previous = current;
        }
        cost.wakes = self.wakes.load(Ordering::Relaxed).saturating_sub(wakes);
        cost.payloads = self.handed.payloads.saturating_sub(payloads);
        cost
    }

    /// A wheel event in the real engine. The fixture updates its title and its fixed
    /// heading from the page's scroll handler. Only the local title can change while
    /// the viewer is away.
    fn scroll_to(&mut self, at: u32, limit: Duration, expect_viewer: bool) {
        self.engine.send(WebViewCommand::Scroll {
            dx: 0.0,
            dy: -240.0,
            x: 120.0,
            y: 200.0,
        });
        let expected = format!("Reading {at}");
        let since = now();
        while self.title != expected || (expect_viewer && !self.handed.texts().contains(&expected))
        {
            assert!(
                now().saturating_duration_since(since) < limit,
                "waiting for {expected:?}, local title {:?}, viewer text {:?}",
                self.title,
                self.handed.texts()
            );
            self.turn();
        }
    }

    /// The page has to scroll and paint locally even though the session's
    /// request for a whole frame must go unanswered.
    fn private_page(&mut self, limit: Duration) -> Value {
        let offered = paint::share_capable();
        // Chromium can finish loading before the first page paint. A wheel sent to
        // the empty surface would prove nothing about the private page. Wait for
        // the background of /scrolling in a local frame, independently of shares.
        let since = now();
        while !self
            .engine
            .frames()
            .lock()
            .expect("local frame")
            .as_ref()
            .is_some_and(|frame| {
                let pixel = frame.rgba.len() / 8;
                frame.rgba.chunks_exact(4).nth(pixel).is_some_and(|rgba| {
                    rgba[0].abs_diff(238) <= 2
                        && rgba[1].abs_diff(250) <= 2
                        && rgba[2].abs_diff(247) <= 2
                })
            })
        {
            assert!(
                now().saturating_duration_since(since) < limit,
                "private page did not paint"
            );
            self.turn();
        }
        self.scroll_to(240, limit, false);
        self.run(Duration::from_millis(500));
        json!({
            "title": self.title,
            "painted_locally": picture(self.engine) != 0,
            "offered": offered || paint::share_capable(),
            "payloads": self.handed.payloads,
            "too_large": self.handed.too_large,
        })
    }

    fn rejoin(&mut self, limit: Duration) -> Value {
        let start = self.handed.scroll_y();
        self.scroll_to(240, limit, true);
        let first = self.handed.scroll_y();
        paint::set_share_watched(false);
        *self.handed = Handed::default();
        self.scroll_to(480, limit, false);
        let while_away = self.handed.payloads;
        paint::set_share_watched(true);
        self.window.draw();
        self.handed.take();
        let since = now();
        while self.handed.receiver.frame().is_none() {
            assert!(
                now().saturating_duration_since(since) < limit,
                "no whole page on rejoining"
            );
            self.turn();
        }
        let rejoined = self.handed.first_y;
        let marker = self.handed.texts();
        self.scroll_to(720, limit, true);
        json!({
            "start": start, "first": first, "while_away": while_away,
            "rejoined": rejoined, "marker": marker, "later": self.handed.scroll_y(),
        })
    }

    /// Measure the time each of the page's next `count` changes took to reach
    /// the receiver. The page stamps each change as `tick N @MILLISECONDS`.
    fn changes(&mut self, count: usize, limit: Duration) -> Vec<u64> {
        let since = now();
        let mut seen: Vec<u64> = Vec::new();
        let mut took = Vec::new();
        while took.len() < count && now().saturating_duration_since(since) < limit {
            self.turn();
            let now = wall().duration_since(UNIX_EPOCH).map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
            for text in self.handed.texts() {
                let Some((_, stamp)) = text.split_once(" @") else {
                    continue;
                };
                let Ok(stamp) = stamp.trim().parse::<u64>() else {
                    continue;
                };
                if text.starts_with("tick ") && !seen.contains(&stamp) {
                    // The first stamp predates the subscription.
                    if !seen.is_empty() {
                        took.push(now.saturating_sub(stamp));
                    }
                    seen.push(stamp);
                }
            }
        }
        took
    }
}

/// Start the same page engine as a Browser window. The capture budget
/// tests alone need a counter between the painter and Chromium.
fn open(asked: &Asked) -> (SharedEngine, Option<Arc<Counted>>) {
    for name in ["TILO_CHROMIUM_HOST", "TILO_CHROMIUM_PROFILE"] {
        assert!(
            std::env::var_os(name).is_some_and(|path| std::path::Path::new(&path).is_absolute()),
            "page_share.py must supply {name}"
        );
    }
    if asked.private {
        let root = tilo_webview::chromium::allocate_private_root().expect("a private profile");
        let engine = tilo_ui_webview::new_private_page_engine(&root)
            .inspect_err(|_| tilo_webview::chromium::release_private_root(&root))
            .expect("a private window");
        return (engine, None);
    }
    let engine = tilo_ui_webview::new_page_engine();
    assert!(
        paint::share_capable(),
        "Browser did not offer its page to the session"
    );
    if !asked.count_captures && asked.slow_capture_ms == 0 {
        return (engine, None);
    }
    let native = engine.wrapped().expect("Browser wraps its Chromium engine");
    let meter = Counted::over(
        Arc::clone(native),
        Duration::from_millis(asked.slow_capture_ms),
    );
    (paint::PaintEngine::streaming(meter.clone()), Some(meter))
}

fn main() {
    let request = std::env::args().nth(1).expect("one JSON request");
    let asked: Asked = serde_json::from_str(&request).expect("page_share.py's request");
    let (engine, meter) = open(&asked);
    let wakes = Arc::new(AtomicUsize::new(0));
    engine.set_waker(Box::new({
        let wakes = Arc::clone(&wakes);
        move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }
    }));
    engine.set_visible(true);
    let mut window = Window::showing(&engine, asked.viewport);
    let mut handed = Handed::default();
    let start = || {
        if let Some(meter) = &meter {
            meter.watched();
        }
        paint::set_share_watched(true);
    };
    if asked.watched_before_load {
        start();
    }
    load(&mut window, &engine, &asked.url, &mut handed);
    if asked.focus {
        engine.send(WebViewCommand::SetFocused(true));
    }
    if let Some(level) = asked.zoom {
        engine.send(WebViewCommand::SetZoomLevel(level));
    }
    if !asked.watched_before_load {
        assert_eq!(
            handed.payloads, 0,
            "the window shared a page before anyone watched"
        );
        start();
    }
    let mut turning = Loop {
        window: &mut window,
        engine: &engine,
        handed: &mut handed,
        wakes: &wakes,
        served: wakes.load(Ordering::Relaxed),
        title: String::new(),
    };
    if asked.private {
        println!(
            "{}",
            turning.private_page(Duration::from_millis(asked.within_ms))
        );
        paint::set_share_watched(false);
        return;
    }
    let (complete_ms, frames) = watch(&mut turning, &asked);
    let captures = meter.as_deref().map(Counted::report);
    turning.run(Duration::from_millis(asked.settle_ms));
    let change_ms = turning.changes(asked.changes, Duration::from_secs(30));
    let scroll = asked
        .scroll
        .then(|| turning.rejoin(Duration::from_millis(asked.within_ms)));
    let still = Duration::from_millis(asked.still_ms);
    let watched = (!still.is_zero()).then(|| {
        turning.run(Duration::from_millis(2500));
        turning.run(still)
    });
    let size = received::page_size(&engine);
    paint::set_share_watched(false);
    let unwatched = (!still.is_zero()).then(|| {
        turning.run(Duration::from_millis(500));
        turning.run(still)
    });
    let texts = handed.texts();
    let items = if asked.items {
        received::items(&handed)
    } else {
        Vec::new()
    };
    let native = engine.wrapped().unwrap_or(&engine);
    if let Some(path) = &asked.snapshot {
        let said = capture::snapshot(native).expect("the engine's layout snapshot of the page");
        std::fs::write(path, said).expect("the snapshot's file");
    }
    println!(
        "{}",
        json!({
            "whole": handed.receiver.frame().is_some(),
            "complete_ms": complete_ms, "frames_drawn": frames,
            "payloads": handed.payloads, "wholes": handed.wholes,
            "whole_bytes": handed.whole_bytes, "largest_payload": handed.largest,
            "largest_carried": paint::MAX_SHARE_PAYLOAD,
            "missing": handed.missing(&asked.expected), "lacks": handed.missing(&asked.has),
            "text_runs": texts.len(), "images": handed.images.len(),
            "image_bytes": handed.images.values().sum::<usize>(),
            "images_missing": handed.images_missing(), "too_large": handed.too_large,
            "captures": captures, "captures_in_all": meter.as_deref().map(Counted::report),
            "order": asked.order.then(|| capture::order(native)), "page": size,
            "change_ms": change_ms, "still_watched": watched, "still_unwatched": unwatched,
            "texts": texts.iter().take(64).collect::<Vec<_>>(), "items": items, "scroll": scroll,
        })
    );
}
