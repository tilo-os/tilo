//! Deterministic in-process engine used by unit tests and `--shots` headless renders. It
//! loads no network content: every "page" is a flat colour derived from a stable hash of
//! the URL, with a darker header band, so different URLs render visibly different frames
//! and pixel assertions stay byte-stable across runs.

use std::sync::{Arc, Mutex};

use super::{
    Frame, FrameSlot, MediaElementInfo, PageFailure, PageNavigation, PageReply, PageRequest,
    WebViewCommand, WebViewEngine, WebViewEvent,
};
use tilo_lock::MutexRecover as _;

/// Height of the darker "chrome" band painted at the top of every test page, in physical
/// pixels.
const HEADER_BAND_PX: u32 = 24;

#[derive(Default)]
struct Inner {
    history: Vec<String>,
    last_navigation_request: u32,
    history_snapshot: Option<(u32, Vec<usize>)>,
    index: usize,
    width: u32,
    height: u32,
    scale_factor: f32,
    events: Vec<WebViewEvent>,
    commands: Vec<WebViewCommand>,
    media_element: Option<MediaElementInfo>,
    page_replies: std::collections::VecDeque<Result<PageReply, PageFailure>>,
    /// What the page holds for a kind of read, by the read's action name:
    /// answered whenever no queued reply answers that read first.
    page_data: std::collections::HashMap<&'static str, serde_json::Value>,
    next_download: u64,
    next_print: u64,
    downloads: std::collections::HashMap<String, String>,
    visibility: Vec<bool>,
    paint_snapshot: Option<String>,
    paint_resources: std::collections::HashMap<String, Vec<u8>>,
    /// What the engine says fields show, by node; `None` for an engine that predates the
    /// ask and answers it with a snapshot.
    paint_shown: Option<std::collections::HashMap<u64, String>>,
    /// The generic family the engine sets a family list like, by the list.
    paint_classes: std::collections::HashMap<String, String>,
    /// The answers to what the paint source asked that the engine holds back, in the order
    /// it was asked; `None` for an engine that answers at once.
    paint_held: Option<Vec<WebViewEvent>>,
    /// How many of the next paint captures the engine never answers.
    paint_captures_lost: usize,
    /// Whether the engine never says what fields show and what face it sets.
    paint_asks_lost: bool,
    /// Whether the engine says its page still loads faces of its own.
    paint_faces_loading: bool,
    /// What a capture answers with; a test page's own pixels until one sets others.
    page_capture: Option<Vec<u8>>,
    measures_document: bool,
    page_events: bool,
    selection: String,
    new_tabs: Vec<(String, bool)>,
    accepts_popups: bool,
    popups: Vec<super::Popup>,
    accepts_page_dialogs: bool,
    /// Whether it was asked for the page's file choosers.
    accepts_file_choosers: bool,
    /// Whether it was asked for the sign-ins servers ask for.
    accepts_http_auth: bool,
    adopted: std::collections::HashMap<u32, Arc<TestEngine>>,
    created: Vec<Arc<TestEngine>>,
    holds_frames: bool,
    holds_departures: bool,
    marks_page_end: bool,
    /// Addresses that fail to load, and the network error each fails with.
    failing: std::collections::HashMap<String, String>,
    /// Whether a navigation's outcome waits until the test releases it, as a page that has
    /// not committed its navigation.
    hold_navigation_outcomes: bool,
    /// The outcomes held, in the order their navigations were asked.
    held_navigation_outcomes: Vec<WebViewEvent>,
    composition: bool,
    text_field: Option<super::TextField>,
    /// The texts released for one site this engine was written, in order.
    released: Vec<ReleasedFill>,
}

/// A text released for one site, as this engine was written it: what a test compares with
/// what it had the text's keeper release. It prints nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct ReleasedFill {
    pub element: String,
    /// The origin it was released for.
    pub at: String,
    pub into: super::FillInto,
    /// The text, as an engine takes it out of the request; `None` for a request whose text
    /// was taken before it came here.
    pub text: Option<String>,
}

pub struct TestEngine {
    inner: Mutex<Inner>,
    frames: FrameSlot,
}

impl TestEngine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                width: 800,
                height: 600,
                scale_factor: 1.0,
                ..Default::default()
            }),
            frames: Arc::new(Mutex::new(None)),
        })
    }

    /// Every command received so far, in order.
    pub fn commands(&self) -> Vec<WebViewCommand> {
        self.lock_inner().commands.clone()
    }

    /// The texts released for one site this engine was written, in order: what an engine
    /// takes out of the request as it writes it into the page.
    pub fn released_fills(&self) -> Vec<ReleasedFill> {
        self.lock_inner().released.clone()
    }

    /// Whether it was asked to hold what the page sends, as a window an agent operates
    /// asks.
    pub fn holds_departures(&self) -> bool {
        self.lock_inner().holds_departures
    }

    pub fn current_uri(&self) -> Option<String> {
        let inner = self.lock_inner();
        inner.history.get(inner.index).cloned()
    }

    /// Configure the deterministic response to a media-element probe.
    pub fn set_media_element(&self, media: Option<MediaElementInfo>) {
        self.lock_inner().media_element = media;
    }

    /// Every visibility change the engine was told, oldest first.
    pub fn visibility_changes(&self) -> Vec<bool> {
        self.lock_inner().visibility.clone()
    }

    /// Answer every later paint capture with this layout snapshot (raw `DOMSnapshot`
    /// JSON), as a real engine would for its current page.
    pub fn set_paint_snapshot(&self, snapshot: impl Into<String>) {
        self.lock_inner().paint_snapshot = Some(snapshot.into());
    }

    /// Say what the fields `shown` names show when asked, as a real engine says a date in
    /// its own words. An engine never told this answers the ask with a layout snapshot, as
    /// one that predates the ask does.
    pub fn set_paint_shown(&self, shown: impl IntoIterator<Item = (u64, String)>) {
        self.lock_inner().paint_shown = Some(shown.into_iter().collect());
    }

    /// Say which generic family the engine sets each family list of `classes` like when
    /// asked, as a real engine says of its machine's faces; of a list not named it says it
    /// is like none. The engine answers the ask from now on.
    pub fn set_paint_classes<'a>(&self, classes: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let mut inner = self.lock_inner();
        inner.paint_classes = classes
            .into_iter()
            .map(|(list, generic)| (list.to_owned(), generic.to_owned()))
            .collect();
        inner.paint_shown.get_or_insert_default();
    }

    /// Hold back every answer to what the paint source asks from now on, as an engine does
    /// that is still at work on a capture: it answers nothing meanwhile, and then
    /// everything in the order it was asked ([`Self::release_paint`]).
    pub fn hold_paint(&self) {
        self.lock_inner().paint_held.get_or_insert_default();
    }

    /// Answer what was held back ([`Self::hold_paint`]), oldest first, and answer at once
    /// again from now on.
    pub fn release_paint(&self) {
        let mut inner = self.lock_inner();
        let held = inner.paint_held.take().unwrap_or_default();
        inner.events.extend(held);
    }

    /// Never answer the next `count` paint captures, as an engine does that lost the
    /// request: what it is asked after them it answers.
    pub fn lose_paint_captures(&self, count: usize) {
        self.lock_inner().paint_captures_lost = count;
    }

    /// Never say what fields show or what class of face a family list is set in from now
    /// on, as an engine does that takes the ask and loses it.
    pub fn lose_paint_asks(&self) {
        self.lock_inner().paint_asks_lost = true;
    }

    /// Say with every later answer that the page still loads faces of its own, as an
    /// engine does until the last of them is there.
    pub fn set_paint_faces_loading(&self) {
        self.lock_inner().paint_faces_loading = true;
    }

    /// Answer what the paint source asked: at once, or when what is held back is released.
    fn answer_paint_locked(inner: &mut Inner, event: WebViewEvent) {
        match &mut inner.paint_held {
            Some(held) => held.push(event),
            None => inner.events.push(event),
        }
    }

    /// Say the engine measures its document (answers
    /// [`WebViewCommand::ReportDocumentSize`]), as a ready host that can does.
    pub fn set_measures_document(&self, measures: bool) {
        self.lock_inner().measures_document = measures;
    }

    /// Say the page asked to open `url` in a new window, as a link the person followed
    /// does.
    pub fn push_new_tab_request(&self, url: impl Into<String>) {
        self.lock_inner().new_tabs.push((url.into(), false));
    }

    /// Say the page opened a popup, as `window.open` with a size does.
    pub fn push_popup(&self, id: u32, url: impl Into<String>, width: u32, height: u32) {
        let mut inner = self.lock_inner();
        if inner.accepts_popups {
            inner.popups.push(super::Popup {
                id,
                url: url.into(),
                width,
                height,
            });
        }
    }

    /// Whether it was asked for the page's popups.
    pub fn accepts_popups(&self) -> bool {
        self.lock_inner().accepts_popups
    }

    /// Whether it was asked for the page's own questions.
    pub fn accepts_page_dialogs(&self) -> bool {
        self.lock_inner().accepts_page_dialogs
    }

    /// Whether it was asked for the file choosers a person opens.
    pub fn accepts_file_choosers(&self) -> bool {
        self.lock_inner().accepts_file_choosers
    }

    /// Whether it was asked for the sign-ins servers ask for.
    pub fn accepts_http_auth(&self) -> bool {
        self.lock_inner().accepts_http_auth
    }

    /// The tabs it created, oldest first.
    pub fn created_tabs(&self) -> Vec<Arc<TestEngine>> {
        self.lock_inner().created.clone()
    }

    /// The engine a popup was adopted as.
    pub fn adopted(&self, id: u32) -> Option<Arc<TestEngine>> {
        self.lock_inner().adopted.get(&id).cloned()
    }

    /// Say the page has `text` selected: a later [`WebViewCommand::CopySelection`]
    /// answers with it.
    pub fn set_selection(&self, text: impl Into<String>) {
        self.lock_inner().selection = text.into();
    }

    /// Report the page's focused field (`None`: nothing editable has the focus), as a
    /// host that takes compositions does.
    pub fn set_text_field(&self, field: Option<super::TextField>) {
        let mut inner = self.lock_inner();
        inner.composition = true;
        inner.text_field = field;
    }

    /// Hold back every frame, as a renderer still laying out a page does, or paint the
    /// page at the view's current size now.
    pub fn hold_frames(&self, hold: bool) {
        let mut inner = self.lock_inner();
        inner.holds_frames = hold;
        if !hold {
            self.render_locked(&inner);
        }
    }

    /// Paint its pages with a document's end mark: the bottom-right 2×2 pixels one level
    /// off the page beneath, as a mail's document marks them
    /// (`mix-blend-mode: difference` with `rgb(1,1,1)`).
    pub fn mark_page_end(&self) {
        self.lock_inner().marks_page_end = true;
    }

    /// Paint the view at its current size in the page's background colour and nothing of
    /// the page, as Chromium paints a resized view before the page has drawn there.
    pub fn paint_before_page(&self) {
        let inner = self.lock_inner();
        let (width, height) = (inner.width.max(1), inner.height.max(1));
        let [r, g, b] = inner
            .history
            .get(inner.index)
            .map_or([0xFF; 3], |uri| Self::page_color(uri));
        let pixels = usize::try_from(width)
            .unwrap_or(usize::MAX)
            .saturating_mul(usize::try_from(height).unwrap_or(usize::MAX));
        *self.lock_frames() = Some(Frame {
            trace_id: None,
            damage: None,
            rgba: Arc::new([r, g, b, 0xFF].repeat(pixels)),
            width,
            height,
        });
    }

    /// Deliver a frame painted for an earlier `width` × `height`, as an engine does that
    /// finishes a paint after the view has moved on.
    pub fn paint_stale(&self, width: u32, height: u32) {
        let bytes = usize::try_from(width)
            .unwrap_or(usize::MAX)
            .saturating_mul(usize::try_from(height).unwrap_or(usize::MAX))
            .saturating_mul(4);
        *self.lock_frames() = Some(Frame {
            trace_id: None,
            damage: None,
            rgba: Arc::new(vec![0x80; bytes]),
            width,
            height,
        });
    }

    /// Make every load of `uri` fail with the network `error` (`ERR_CONNECTION_REFUSED`),
    /// as an unreachable site does: the engine reports the address, the failure and its
    /// history, and an owned navigation's outcome carries the error.
    pub fn fail_address(&self, uri: impl Into<String>, error: impl Into<String>) {
        self.lock_inner().failing.insert(uri.into(), error.into());
    }

    /// Hold every navigation's outcome until the test releases it, so a test decides when a
    /// navigation commits.
    pub fn hold_navigation_outcomes(&self) {
        self.lock_inner().hold_navigation_outcomes = true;
    }

    /// Release the outcome of the navigation asked as `request_id`: the page committed it.
    pub fn release_navigation(&self, request_id: u32) {
        let mut inner = self.lock_inner();
        if let Some(index) = inner
            .held_navigation_outcomes
            .iter()
            .position(|event| {
                matches!(event, WebViewEvent::NavigationOutcome { request_id: id, .. } if *id == request_id)
            })
        {
            let event = inner.held_navigation_outcomes.remove(index);
            inner.events.push(event);
        }
    }

    /// Deliver `event` on the next drain, as the engine would on its own (a page
    /// reporting its document size).
    pub fn hold(&self, request: super::HeldRequest) {
        self.push_event(WebViewEvent::HeldRequest(request));
    }

    pub fn push_event(&self, event: WebViewEvent) {
        self.lock_inner().events.push(event);
    }

    /// Say, as a ready host does, whether this engine sends
    /// [`WebViewEvent::PageResource`] and [`WebViewEvent::PageChanged`] of its
    /// own accord. It says it does not until a test sets it.
    pub fn set_page_events(&self, tells: bool) {
        self.lock_inner().page_events = tells;
    }

    /// A person typed straight into the page: the engine set `entry` down at
    /// the place `seq` of its record and says so, as no action's answer
    /// carries it. Delivered on the next drain.
    pub fn emit_page_resource(&self, seq: u64, mut entry: serde_json::Value) {
        if let Some(fields) = entry.as_object_mut() {
            fields.insert("seq".into(), seq.into());
        }
        self.push_event(WebViewEvent::PageResource { seq, entry });
    }

    /// The page changed a field or a form of itself, or a person typed into
    /// one: the engine says which, and never what a field holds. Delivered
    /// on the next drain.
    pub fn emit_page_changed(&self, change: super::PageChange) {
        self.push_event(WebViewEvent::PageChanged(change));
    }

    /// Answer every later page capture with these pixels (a PNG), as a real engine paints
    /// the page it shows.
    pub fn set_page_capture(&self, image: impl Into<Vec<u8>>) {
        self.lock_inner().page_capture = Some(image.into());
    }

    /// Queue the answer to the next page request.
    pub fn push_page_reply(&self, reply: Result<PageReply, PageFailure>) {
        self.lock_inner().page_replies.push_back(reply);
    }

    /// Answer every later page read of the kind `action` names
    /// ([`PageRequest::action`]: `fields`, `forms`, `log`) with `data`,
    /// as a page that holds this state answers however often it is read,
    /// until a test sets another. A reply queued with
    /// [`Self::push_page_reply`] still answers first.
    pub fn set_page_data(&self, action: &'static str, data: serde_json::Value) {
        self.lock_inner().page_data.insert(action, data);
    }

    fn page_reply_locked(
        inner: &mut Inner,
        request: &PageRequest,
    ) -> Result<PageReply, PageFailure> {
        if let Some(reply) = inner.page_replies.pop_front() {
            return reply;
        }
        let url = inner.history.get(inner.index).cloned().unwrap_or_default();
        Ok(PageReply {
            outline: matches!(
                request,
                PageRequest::Outline { .. } | PageRequest::Changes { .. }
            )
            .then(|| format!("- document \"{url} — test page\"")),
            data: match request {
                // What a test said the page holds for this kind of read.
                _ if inner.page_data.contains_key(request.action()) => {
                    inner.page_data.get(request.action()).cloned()
                }
                PageRequest::Console { .. } | PageRequest::Network { .. } => {
                    Some(serde_json::json!({"entries": [], "next": 0, "dropped": 0}))
                }
                // A tab nothing has operated yet has an empty record, and a
                // test page has no fields.
                PageRequest::Log { since } => Some(serde_json::json!({
                    "entries": [], "next": since, "more": false, "dropped": 0, "waiting": 0,
                })),
                PageRequest::Fields { .. } => Some(serde_json::json!({"fields": []})),
                // A test page holds no words to find and asks nothing.
                PageRequest::Search { .. } => Some(serde_json::json!({"matches": [], "total": 0})),
                PageRequest::Forms { .. } => Some(serde_json::json!({"forms": []})),
                // And it shows no table.
                PageRequest::Table { .. } => Some(serde_json::json!({"tables": []})),
                PageRequest::FillForm { form, .. } => Some(serde_json::json!({
                    "form": form, "signature": "", "results": [], "set": [],
                    "submitted": false, "now_asks": [], "unanswered": [],
                })),
                PageRequest::At { x, y, .. } => {
                    Some(serde_json::json!({"x": x, "y": y, "element": null}))
                }
                // A wait without words finds the page quiet; one with words
                // finds it saying what was waited for, and no longer saying
                // what was waited to be gone.
                PageRequest::Settle {
                    text: None,
                    gone: None,
                    ..
                } => Some(serde_json::json!({"settled": true, "waited_ms": 0})),
                PageRequest::Settle { text, gone, .. } => {
                    let mut data = serde_json::json!({"timed_out": false, "waited_ms": 0});
                    if text.is_some() {
                        data["appeared"] = true.into();
                        data["line"] = 1.into();
                    }
                    if gone.is_some() {
                        data["gone"] = true.into();
                    }
                    Some(data)
                }
                PageRequest::Find {
                    role, name, nth, ..
                } => Some(serde_json::json!({
                    "element": "d1e1",
                    "role": role.clone().unwrap_or_else(|| "textbox".into()),
                    "name": name.clone().unwrap_or_default(),
                    "line": "- textbox \"Email\" [ref=d1e1]",
                    "nth": nth.unwrap_or(1),
                    "matches": 1,
                })),
                _ => None,
            },
            // A capture answers with the picture it painted, and nothing else: the engine
            // paints pixels, it does not read anything back.
            image: match request {
                PageRequest::Capture { .. } => {
                    Some(inner.page_capture.clone().unwrap_or_else(test_png))
                }
                _ => None,
            },
            message: "Done".into(),
            url,
            navigation: if matches!(
                request,
                PageRequest::Click { .. }
                    | PageRequest::Press { .. }
                    | PageRequest::Fill { .. }
                    | PageRequest::FillReleased { .. }
                    | PageRequest::Select { .. }
                    | PageRequest::Submit { .. }
                    | PageRequest::FillForm { .. }
            ) {
                PageNavigation::Possible
            } else {
                PageNavigation::None
            },
            loading: false,
            record: super::PageResourceNote::default(),
        })
    }

    /// Stable page colour for a URL — exposed so tests can compute the expected pixels.
    pub fn page_color(uri: &str) -> [u8; 3] {
        let mut h: u32 = 2_166_136_261;
        for b in uri.bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(16_777_619);
        }
        // The low three bytes of the hash, big-endian — equivalent to the old
        // `(h >> 16) as u8, (h >> 8) as u8, h as u8` but without a truncating cast.
        let [_, r, g, b] = h.to_be_bytes();
        [r, g, b]
    }

    fn render_locked(&self, inner: &Inner) {
        if inner.holds_frames {
            return;
        }
        let Some(uri) = inner.history.get(inner.index) else {
            return;
        };
        let (width, height) = (inner.width.max(1), inner.height.max(1));
        let [r, g, b] = Self::page_color(uri);
        let band = [r / 2, g / 2, b / 2];
        let pixel_count = usize::try_from(width)
            .unwrap_or(usize::MAX)
            .saturating_mul(usize::try_from(height).unwrap_or(usize::MAX));
        let mut rgba = Vec::with_capacity(pixel_count.saturating_mul(4));
        for y in 0..height {
            let px: [u8; 3] = if y < HEADER_BAND_PX { band } else { [r, g, b] };
            for x in 0..width {
                let mark = inner.marks_page_end
                    && x.saturating_add(2) >= width
                    && y.saturating_add(2) >= height;
                let px = if mark { px.map(|c| c.abs_diff(1)) } else { px };
                rgba.extend_from_slice(&[px[0], px[1], px[2], 0xFF]);
            }
        }
        *self.lock_frames() = Some(Frame {
            trace_id: None,
            damage: None,
            rgba: Arc::new(rgba),
            width,
            height,
        });
    }

    fn emit_navigation_locked(&self, inner: &mut Inner) {
        inner.history_snapshot = None;
        let Some(uri) = inner.history.get(inner.index).cloned() else {
            return;
        };
        inner.events.push(WebViewEvent::UriChanged(uri.clone()));
        if let Some(error) = inner.failing.get(&uri).cloned() {
            inner.events.push(WebViewEvent::LoadFailed { uri, error });
        } else {
            inner
                .events
                .push(WebViewEvent::TitleChanged(format!("{uri} — test page")));
            inner.events.push(WebViewEvent::LoadProgress(1.0));
            inner.events.push(WebViewEvent::LoadFinished);
        }
        inner.events.push(WebViewEvent::HistoryChanged {
            can_go_back: inner.index > 0,
            can_go_forward: inner.index.saturating_add(1) < inner.history.len(),
        });
        self.render_locked(inner);
    }
}

impl TestEngine {
    fn navigate_locked(
        &self,
        inner: &mut Inner,
        command: super::NavigationCommand,
    ) -> Result<(), String> {
        match command {
            super::NavigationCommand::Navigate { url } => {
                if !inner.history.is_empty() {
                    inner.history.truncate(inner.index.saturating_add(1));
                }
                inner.history.push(url);
                inner.index = inner.history.len().saturating_sub(1);
            }
            super::NavigationCommand::Back if inner.index > 0 => inner.index -= 1,
            super::NavigationCommand::Forward
                if inner.index.saturating_add(1) < inner.history.len() =>
            {
                inner.index += 1
            }
            super::NavigationCommand::Reload if !inner.history.is_empty() => {}
            super::NavigationCommand::HistoryEntry {
                history_request_id,
                id,
            } => {
                let index = usize::try_from(id.saturating_sub(1)).unwrap_or(usize::MAX);
                if !inner
                    .history_snapshot
                    .as_ref()
                    .is_some_and(|(request, indices)| {
                        *request == history_request_id && indices.contains(&index)
                    })
                {
                    return Err("The history entry is no longer available".into());
                }
                inner.index = index;
            }
            _ => return Err("Navigation is unavailable".into()),
        }
        self.emit_navigation_locked(inner);
        Ok(())
    }

    fn emit_history_locked(
        inner: &mut Inner,
        request_id: u32,
        direction: super::NavigationDirection,
    ) {
        let indices: Vec<_> = match direction {
            super::NavigationDirection::Back => (0..inner.index).rev().take(12).collect(),
            super::NavigationDirection::Forward => (inner.index.saturating_add(1)
                ..inner.history.len())
                .take(12)
                .collect(),
        };
        let entries = indices
            .iter()
            .filter_map(|&index| {
                inner.history.get(index).map(|url| super::NavigationEntry {
                    id: u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX),
                    url: url.clone(),
                    title: format!("{url} — test page"),
                })
            })
            .collect();
        inner.history_snapshot = Some((request_id, indices));
        inner.events.push(WebViewEvent::NavigationHistory {
            request_id,
            direction,
            entries,
        });
    }

    fn emit_media_locked(inner: &mut Inner, request_id: u64, element_id: Option<String>) {
        let element = inner
            .media_element
            .clone()
            .filter(|element| element_id.is_none_or(|id| element.element_id == id));
        let event = element.map_or(
            WebViewEvent::MediaElementUnavailable { request_id },
            |element| WebViewEvent::MediaElement {
                request_id,
                element,
            },
        );
        inner.events.push(event);
    }

    /// Recovers the mutex if a panicking test callback poisoned it while holding the
    /// lock, rather than making every later call into the engine panic too.
    fn lock_inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock_recover()
    }

    fn lock_frames(&self) -> std::sync::MutexGuard<'_, Option<Frame>> {
        self.frames.lock_recover()
    }
}

impl WebViewEngine for TestEngine {
    fn measures_document(&self) -> bool {
        self.lock_inner().measures_document
    }

    fn tells_page_events(&self) -> bool {
        self.lock_inner().page_events
    }

    fn supports_composition(&self) -> bool {
        self.lock_inner().composition
    }

    fn text_field(&self) -> Option<super::TextField> {
        self.lock_inner().text_field
    }

    fn take_new_tab_requests(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.lock_inner().new_tabs)
    }

    fn create_tab(&self) -> Result<super::SharedEngine, String> {
        let tab = TestEngine::new();
        self.lock_inner().created.push(tab.clone());
        Ok(tab)
    }

    fn accept_popups(&self) {
        self.lock_inner().accepts_popups = true;
    }

    fn hold_departures(&self) {
        self.lock_inner().holds_departures = true;
    }

    fn accept_page_dialogs(&self) {
        self.lock_inner().accepts_page_dialogs = true;
    }

    fn accept_file_choosers(&self) {
        self.lock_inner().accepts_file_choosers = true;
    }

    fn accept_http_auth(&self) {
        self.lock_inner().accepts_http_auth = true;
    }

    fn take_popups(&self) -> Vec<super::Popup> {
        std::mem::take(&mut self.lock_inner().popups)
    }

    fn adopt_popup(&self, popup: u32) -> Result<super::SharedEngine, String> {
        let engine = TestEngine::new();
        self.lock_inner().adopted.insert(popup, engine.clone());
        Ok(engine)
    }

    fn navigate_owned(
        &self,
        request_id: u32,
        command: super::NavigationCommand,
    ) -> Result<(), String> {
        if !super::navigation_request_id(request_id) || !command.valid() {
            return Err("Invalid owned navigation request".into());
        }
        let mut inner = self.lock_inner();
        if request_id <= inner.last_navigation_request {
            return Err("Navigation request IDs must increase without reuse".into());
        }
        if inner
            .events
            .iter()
            .filter(|event| matches!(event, WebViewEvent::NavigationOutcome { .. }))
            .count()
            >= 32
        {
            return Err("Navigation outcome capacity reached".into());
        }
        inner.last_navigation_request = request_id;
        inner.commands.push(WebViewCommand::ScopedNavigation {
            request_id,
            command: command.clone(),
        });
        let error = self.navigate_locked(&mut inner, command).err();
        let uri = inner.history.get(inner.index).cloned().unwrap_or_default();
        let error = error.or_else(|| inner.failing.get(&uri).cloned());
        let outcome = WebViewEvent::NavigationOutcome {
            request_id,
            uri,
            error,
        };
        if inner.hold_navigation_outcomes {
            inner.held_navigation_outcomes.push(outcome);
        } else {
            inner.events.push(outcome);
        }
        Ok(())
    }
    fn set_visible(&self, visible: bool) {
        self.lock_inner().visibility.push(visible);
    }
    #[allow(
        clippy::too_many_lines,
        reason = "the deterministic command interpreter keeps each WebView command's recorded test effect in one exhaustive match"
    )]
    fn send(&self, cmd: WebViewCommand) {
        if let WebViewCommand::ScopedNavigation {
            request_id,
            command,
        } = cmd
        {
            let _ = self.navigate_owned(request_id, command);
            return;
        }
        let mut inner = self.lock_inner();
        inner.commands.push(cmd.clone());
        match cmd {
            // The test engine keeps no extensions: what is installed is the device's, and a test
            // that needs an inventory pushes the event its engine would answer with.
            WebViewCommand::ExtensionList { request_id } => {
                inner.events.push(WebViewEvent::ExtensionList {
                    request_id,
                    installed: Vec::new(),
                    message: String::new(),
                });
            }
            WebViewCommand::ExtensionInstall { request_id, .. }
            | WebViewCommand::ExtensionInstallStore { request_id, .. }
            | WebViewCommand::ExtensionEnable { request_id, .. }
            | WebViewCommand::ExtensionRemove { request_id, .. } => {
                inner.events.push(WebViewEvent::ExtensionOutcome {
                    request_id,
                    ok: true,
                    kind: String::new(),
                    message: String::new(),
                    id: String::new(),
                });
            }
            WebViewCommand::ExtensionUpdateCheck { request_id } => {
                inner.events.push(WebViewEvent::ExtensionUpdates {
                    request_id,
                    checked: 0,
                    updated: Vec::new(),
                    failed: Vec::new(),
                });
            }
            WebViewCommand::CancelScopedNavigation { request_id } => {
                inner.events.retain(|event| !matches!(event, WebViewEvent::NavigationOutcome { request_id: id, .. } if *id == request_id));
            }
            WebViewCommand::SetAudioMuted(muted) => {
                inner.events.push(WebViewEvent::AudioMutedChanged(muted));
            }
            WebViewCommand::Navigate(uri) => {
                if !inner.history.is_empty() {
                    let cut = inner.index.saturating_add(1);
                    inner.history.truncate(cut);
                }
                inner.history.push(uri);
                inner.index = inner.history.len().saturating_sub(1);
                self.emit_navigation_locked(&mut inner);
            }
            WebViewCommand::RequestNavigationHistory {
                request_id,
                direction,
            } => {
                Self::emit_history_locked(&mut inner, request_id, direction);
            }
            WebViewCommand::NavigateToHistoryEntry { request_id, id } => {
                let index = usize::try_from(id.saturating_sub(1)).unwrap_or(usize::MAX);
                if inner
                    .history_snapshot
                    .as_ref()
                    .is_some_and(|(request, indices)| {
                        *request == request_id && indices.contains(&index)
                    })
                {
                    inner.index = index;
                    self.emit_navigation_locked(&mut inner);
                }
            }
            WebViewCommand::GoBack => {
                if inner.index > 0 {
                    inner.index = inner.index.saturating_sub(1);
                    self.emit_navigation_locked(&mut inner);
                }
            }
            WebViewCommand::GoForward => {
                if inner.index.saturating_add(1) < inner.history.len() {
                    inner.index = inner.index.saturating_add(1);
                    self.emit_navigation_locked(&mut inner);
                }
            }
            WebViewCommand::Reload => {
                if !inner.history.is_empty() {
                    self.emit_navigation_locked(&mut inner);
                }
            }
            WebViewCommand::Resize {
                width,
                height,
                scale_factor,
            } => {
                inner.width = width;
                inner.height = height;
                inner.scale_factor = scale_factor;
                self.render_locked(&inner);
            }
            // As a browsing profile's host: it takes the person's own sign-ins of every site
            // that are still current, and no service's, which only a profile of that service's
            // own takes.
            WebViewCommand::ImportServiceSession(request) => {
                let imported = request.session.service
                    == browser_continuity_core::sessions::Service::Web
                    && request.valid();
                inner.events.push(WebViewEvent::ServiceSessionResult(
                    super::ServiceSessionReply {
                        request_id: request.request_id,
                        session_id: request.session.session_id.clone(),
                        service: request.session.service,
                        imported,
                        cookie_count: if imported {
                            request.session.cookies.len()
                        } else {
                            0
                        },
                        origin_storage_count: 0,
                    },
                ));
            }
            WebViewCommand::ScopedNavigation { .. }
            | WebViewCommand::SetBlockingScripts(_)
            | WebViewCommand::SetSiteExceptions(_)
            | WebViewCommand::RequestSiteStatus { .. }
            | WebViewCommand::DevTools { .. }
            | WebViewCommand::Credentials(_)
            | WebViewCommand::SiteAction { .. }
            | WebViewCommand::StopLoading
            | WebViewCommand::ExitFullscreen
            | WebViewCommand::MouseMove { .. }
            | WebViewCommand::MouseButton { .. }
            | WebViewCommand::Scroll { .. }
            | WebViewCommand::Key { .. }
            | WebViewCommand::SetFocused(_)
            | WebViewCommand::SetContentFilter(_)
            | WebViewCommand::SetNativeFilterRules { .. }
            | WebViewCommand::SetContentFilters { .. }
            | WebViewCommand::SetUserScripts(_)
            | WebViewCommand::ClearWebsiteData
            | WebViewCommand::SetClearOnExit(_)
            | WebViewCommand::ShowDeveloperTools
            | WebViewCommand::PermissionDecision { .. }
            | WebViewCommand::PermissionDismissed { .. }
            | WebViewCommand::ExtensionAccess { .. }
            | WebViewCommand::ExtensionGrants { .. }
            | WebViewCommand::ExtensionPermissionDecision { .. }
            | WebViewCommand::ExtensionForget { .. }
            | WebViewCommand::ExtensionIdentity { .. }
            | WebViewCommand::ExtensionPanel { .. }
            | WebViewCommand::ExtensionSignInPanel { .. }
            | WebViewCommand::ExtensionClick { .. }
            | WebViewCommand::ExtensionMenuChoice { .. }
            | WebViewCommand::ExtensionNotificationChosen { .. }
            | WebViewCommand::ExtensionOmnibox { .. }
            | WebViewCommand::ExtensionOpenSidePanel { .. }
            | WebViewCommand::ExtensionSidePanelPage { .. }
            | WebViewCommand::ExtensionCommandKey { .. }
            | WebViewCommand::AnswerDownload { .. }
            | WebViewCommand::SaveDownload { .. }
            | WebViewCommand::Find { .. }
            | WebViewCommand::ContextMenuAction { .. }
            | WebViewCommand::AnswerPageDialog { .. }
            | WebViewCommand::AnswerFileChooser { .. }
            | WebViewCommand::AnswerHttpAuth { .. }
            | WebViewCommand::AnswerDeparture { .. }
            | WebViewCommand::StopFinding
            | WebViewCommand::SetZoomLevel(_)
            | WebViewCommand::ReportDocumentSize(_)
            | WebViewCommand::AnswerClipboardRead { .. }
            | WebViewCommand::ImeComposition { .. }
            | WebViewCommand::ImeCommit(_)
            | WebViewCommand::ImeCancel
            | WebViewCommand::ImeFinish
            // The test engine runs a page action as it arrives, so there is never one
            // left to stop.
            | WebViewCommand::CancelPage { .. } => {}
            WebViewCommand::CopySelection { request_id } => {
                let text = inner.selection.clone();
                inner
                    .events
                    .push(WebViewEvent::SelectionText { request_id, text });
            }
            WebViewCommand::RequestMediaElement { request_id } => {
                Self::emit_media_locked(&mut inner, request_id, None);
            }
            WebViewCommand::RequestMediaElementById {
                request_id,
                element_id,
            } => {
                Self::emit_media_locked(&mut inner, request_id, Some(element_id));
            }
            WebViewCommand::Page {
                request_id,
                request,
                ..
            } => {
                if let PageRequest::FillReleased {
                    element,
                    text,
                    at,
                    into,
                } = &request
                {
                    // An engine takes the text as it writes the command: no copy of the
                    // request, the one kept above among them, holds it afterwards.
                    let text = text.take().map(|text| text.as_str().to_owned());
                    inner.released.push(ReleasedFill {
                        element: element.clone(),
                        at: at.clone(),
                        into: *into,
                        text,
                    });
                }
                let result = Self::page_reply_locked(&mut inner, &request);
                inner
                    .events
                    .push(WebViewEvent::PageResult { request_id, result });
            }
            WebViewCommand::PaintCapture { request_id } => {
                if inner.paint_captures_lost > 0 {
                    inner.paint_captures_lost = inner.paint_captures_lost.saturating_sub(1);
                } else {
                    let snapshot = inner.paint_snapshot.clone();
                    Self::answer_paint_locked(
                        &mut inner,
                        WebViewEvent::PaintSnapshot {
                            request_id,
                            snapshot,
                        },
                    );
                }
            }
            WebViewCommand::PaintShown {
                request_id,
                nodes,
                families,
            } => {
                let event = match &inner.paint_shown {
                    Some(shown) => WebViewEvent::PaintShown {
                        request_id,
                        shown: Some(
                            nodes
                                .iter()
                                .filter_map(|node| Some((*node, shown.get(node)?.clone())))
                                .collect(),
                        ),
                        classes: families
                            .iter()
                            .map(|list| inner.paint_classes.get(list).cloned().unwrap_or_default())
                            .collect(),
                        settled: !inner.paint_faces_loading,
                    },
                    None => WebViewEvent::PaintSnapshot {
                        request_id,
                        snapshot: inner.paint_snapshot.clone(),
                    },
                };
                if !inner.paint_asks_lost {
                    Self::answer_paint_locked(&mut inner, event);
                }
            }
            WebViewCommand::PaintResource { request_id, url } => {
                let bytes = inner.paint_resources.get(&url).cloned();
                Self::answer_paint_locked(
                    &mut inner,
                    WebViewEvent::PaintResource { request_id, bytes },
                );
            }
            WebViewCommand::StartDownload { uri } => {
                if !(uri.starts_with("http://") || uri.starts_with("https://")) {
                    drop(inner);
                    return;
                }
                inner.next_download = inner.next_download.saturating_add(1);
                let id = format!("test-download-{}", inner.next_download);
                inner.downloads.insert(id.clone(), uri.clone());
                inner.events.push(WebViewEvent::DownloadRequested {
                    id,
                    uri,
                    suggested_filename: "download.bin".into(),
                });
            }
            // What a page's request for the address carries: a test site's session cookie.
            WebViewCommand::RequestDownload { id, uri } => {
                inner.events.push(WebViewEvent::DownloadRequest {
                    id,
                    url: uri,
                    name: String::new(),
                    referrer: String::new(),
                    cookies: "session=test".into(),
                    user_agent: String::new(),
                    again: true,
                });
            }
            WebViewCommand::SetDownloadDestination { id, path } => {
                if std::path::Path::new(&path).is_absolute()
                    && inner.downloads.remove(&id).is_some()
                {
                    inner.events.push(WebViewEvent::DownloadProgress {
                        id: id.clone(),
                        received_bytes: 1024,
                        total_bytes: Some(1024),
                        progress: 1.0,
                    });
                    inner
                        .events
                        .push(WebViewEvent::DownloadFinished { id, path });
                }
            }
            WebViewCommand::CancelDownload { id } => {
                if inner.downloads.remove(&id).is_some() {
                    inner.events.push(WebViewEvent::DownloadFailed {
                        id,
                        error: "Cancelled by user".into(),
                        cancelled: true,
                    });
                }
            }
            WebViewCommand::PrintToPdf { request_id } => {
                inner.next_print = inner.next_print.saturating_add(1);
                let path = format!("/tmp/tilo-test-print-{}.pdf", inner.next_print);
                inner.events.push(WebViewEvent::PrintResult {
                    request_id,
                    ok: true,
                    path,
                    name: "page.pdf".into(),
                    message: String::new(),
                });
            }
        }
        drop(inner);
    }

    fn frames(&self) -> FrameSlot {
        self.frames.clone()
    }

    fn drain_events(&self) -> Vec<WebViewEvent> {
        std::mem::take(&mut self.lock_inner().events)
    }
}

/// One pixel, in the page's own colour, as a real PNG.
const TEST_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNQcEgAAAFEAMELjZZCAAAAAElFTkSuQmCC";

/// The picture a test page paints when a test sets none: one pixel, in the page's own
/// colour, so an answer is a real PNG and nothing else.
fn test_png() -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(TEST_PNG_BASE64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn the_test_engine_stands_in_for_a_page_engine;

        phase navigate_emits_full_event_sequence_and_renders;
        {
            let engine = TestEngine::new();
            engine.send(WebViewCommand::Navigate("https://example.org".into()));

            let events = engine.drain_events();
            assert_eq!(
                events[0],
                WebViewEvent::UriChanged("https://example.org".into())
            );
            assert!(
                matches!(events[1], WebViewEvent::TitleChanged(ref t) if t.contains("example.org"))
            );
            assert!(events.contains(&WebViewEvent::LoadFinished));
            assert!(events.contains(&WebViewEvent::HistoryChanged {
                can_go_back: false,
                can_go_forward: false
            }));
            assert!(engine.drain_events().is_empty());

            let frame = engine
                .frames()
                .lock()
                .unwrap()
                .clone()
                .expect("frame rendered");
            assert_eq!((frame.width, frame.height), (800, 600));
            let [r, g, b] = TestEngine::page_color("https://example.org");
            // First pixel is in the header band; below it is the page colour.
            let below = (HEADER_BAND_PX * frame.width * 4) as usize;
            assert_eq!(&frame.rgba[below..below + 4], &[r, g, b, 0xFF]);
            assert_eq!(&frame.rgba[0..4], &[r / 2, g / 2, b / 2, 0xFF]);
        }

        phase different_urls_render_different_colors;
        {
            assert_ne!(
                TestEngine::page_color("https://example.org"),
                TestEngine::page_color("https://example.com"),
            );
        }

        phase resize_rerenders_at_new_dimensions;
        {
            let engine = TestEngine::new();
            engine.send(WebViewCommand::Navigate("https://example.org".into()));
            engine.send(WebViewCommand::Resize {
                width: 320,
                height: 200,
                scale_factor: 2.0,
            });
            let frame = engine.frames().lock().unwrap().clone().unwrap();
            assert_eq!((frame.width, frame.height), (320, 200));
            assert_eq!(frame.rgba.len(), 320 * 200 * 4);
        }

        phase input_commands_are_recorded;
        {
            let engine = TestEngine::new();
            engine.send(WebViewCommand::MouseMove { x: 3.0, y: 4.0 });
            engine.send(WebViewCommand::SetFocused(true));
            let cmds = engine.commands();
            assert_eq!(cmds.len(), 2);
            assert_eq!(cmds[0], WebViewCommand::MouseMove { x: 3.0, y: 4.0 });
        }

        phase media_probe_reports_configured_visible_element;
        {
            let engine = TestEngine::new();
            let element = MediaElementInfo {
                element_id: "media:test".into(),
                viewport_rect: [0.2, 0.1, 0.6, 0.5],
                intrinsic_size: [1280, 720],
                label: "Video".into(),
            };
            engine.set_media_element(Some(element.clone()));
            engine.send(WebViewCommand::RequestMediaElement { request_id: 7 });
            assert_eq!(
                engine.drain_events(),
                vec![WebViewEvent::MediaElement {
                    request_id: 7,
                    element: element.clone(),
                }]
            );
            engine.send(WebViewCommand::RequestMediaElementById {
                request_id: 8,
                element_id: "media:test".into(),
            });
            assert_eq!(
                engine.drain_events(),
                vec![WebViewEvent::MediaElement {
                    request_id: 8,
                    element,
                }]
            );
        }

        phase download_lifecycle_requires_web_url_and_absolute_portal_destination;
        {
            #[cfg(windows)]
            let destination = "C:/Temp/guide.pdf";
            #[cfg(not(windows))]
            let destination = "/tmp/guide.pdf";
            let engine = TestEngine::new();
            engine.send(WebViewCommand::StartDownload {
                uri: "file:///etc/passwd".into(),
            });
            assert!(engine.drain_events().is_empty());

            engine.send(WebViewCommand::StartDownload {
                uri: "https://example.test/archive.zip".into(),
            });
            let requested = engine.drain_events();
            let id = match requested.as_slice() {
                [WebViewEvent::DownloadRequested { id, .. }] => id.clone(),
                _ => panic!("expected one genuine download request"),
            };
            engine.send(WebViewCommand::SetDownloadDestination {
                id: id.clone(),
                path: "relative/archive.zip".into(),
            });
            assert!(engine.drain_events().is_empty());
            engine.send(WebViewCommand::CancelDownload { id: id.clone() });
            assert!(matches!(
                engine.drain_events().as_slice(),
                [WebViewEvent::DownloadFailed {
                    id: failed_id,
                    cancelled: true,
                    ..
                }] if failed_id == &id
            ));

            engine.send(WebViewCommand::StartDownload {
                uri: "https://example.test/guide.pdf".into(),
            });
            let requested = engine.drain_events();
            let id = match requested.as_slice() {
                [WebViewEvent::DownloadRequested { id, .. }] => id.clone(),
                _ => panic!("expected one genuine download request"),
            };
            engine.send(WebViewCommand::SetDownloadDestination {
                id: id.clone(),
                path: destination.into(),
            });
            assert!(matches!(
                engine.drain_events().as_slice(),
                [WebViewEvent::DownloadProgress { id: progress_id, .. }, WebViewEvent::DownloadFinished { id: finished_id, path }]
                    if progress_id == &id && finished_id == &id && path == destination
            ));
        }

        phase history_back_forward_walks_and_reports_state;
        {
            let engine = TestEngine::new();
            engine.send(WebViewCommand::Navigate("https://a.test".into()));
            engine.send(WebViewCommand::Navigate("https://b.test".into()));
            engine.drain_events();

            engine.send(WebViewCommand::GoBack);
            assert_eq!(engine.current_uri().as_deref(), Some("https://a.test"));
            let events = engine.drain_events();
            assert!(events.contains(&WebViewEvent::HistoryChanged {
                can_go_back: false,
                can_go_forward: true
            }));

            engine.send(WebViewCommand::GoForward);
            assert_eq!(engine.current_uri().as_deref(), Some("https://b.test"));

            engine.drain_events();
            engine.send(WebViewCommand::GoForward);
            assert!(engine.drain_events().is_empty());
        }

        phase navigate_after_back_truncates_forward_history;
        {
            let engine = TestEngine::new();
            engine.send(WebViewCommand::Navigate("https://a.test".into()));
            engine.send(WebViewCommand::Navigate("https://b.test".into()));
            engine.send(WebViewCommand::GoBack);
            engine.send(WebViewCommand::Navigate("https://c.test".into()));
            engine.drain_events();

            engine.send(WebViewCommand::GoBack);
            assert_eq!(engine.current_uri().as_deref(), Some("https://a.test"));
        }
    }
}
