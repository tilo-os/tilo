//! The same terminal across an instance's patch connection. The window
//! owns presentation only. The host encodes keys with the live shell's
//! current modes, enforces its link policy and keeps the command history.

use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use super::{
    Button, GridPos, GridSelection, Held, Key, Keys, Modes, Placement, Screen, Session,
    SessionEvent,
};

#[derive(Serialize, Deserialize)]
enum Input {
    Key(Key, Option<String>, Held),
    Text(String),
    Paste(String),
    Mouse(Button, bool, Held, usize, usize),
    Focus(bool),
    Size(u16, u16),
    Clipboard(bool),
}

#[derive(Default, Serialize, Deserialize)]
struct Frame {
    screen: Screen,
    modes: Modes,
    ended: bool,
    events: Vec<SessionEvent>,
    links: Vec<String>,
    pictures: Vec<(Placement, Vec<u8>)>,
}

/// The last change this window has received. A session id alone never
/// authorizes input. Only the instance that opened the shell has this end.
#[derive(Default)]
pub struct Publisher {
    revision: Option<u64>,
    cursor: u64,
}

impl Publisher {
    /// Forward input to the session this instance opened.
    pub fn apply(session: &dyn Session, bytes: &[u8]) {
        let Ok(input) = postcard::from_bytes::<Input>(bytes) else {
            return;
        };
        match input {
            Input::Key(key, text, held) => session.key(key, text.as_deref(), held),
            Input::Text(text) => session.text(&text),
            Input::Paste(text) => session.paste(&text),
            Input::Mouse(button, pressed, held, col, row) => {
                session.mouse(button, pressed, held, col, row);
            }
            Input::Focus(focused) => session.focus(focused),
            Input::Size(cols, rows) => session.resize(cols, rows),
            Input::Clipboard(allow) => session.allow_clipboard(allow),
        }
    }

    /// Encode changes once, including events with no visible output.
    pub fn changed(&mut self, session: &dyn Session) -> Option<Vec<u8>> {
        let revision = session.revision();
        let (events, cursor) = session.events(self.cursor);
        if self.revision == Some(revision) && events.is_empty() {
            return None;
        }
        let screen = session.screen();
        let links = screen
            .links
            .values()
            .filter(|url| session.public_link(url))
            .cloned()
            .collect();
        let mut frame = Frame {
            screen: (*screen).clone(),
            modes: session.modes(),
            ended: session.ended(),
            events,
            links,
            pictures: Vec::new(),
        };
        // The history stays on the host. Keep a bounded tail for scrolling
        // here and never let a picture crowd the prompt out of a frame.
        let mut room = 2 * 1024 * 1024;
        for placement in session.placements() {
            if let Some(image) = session.image_bytes(&placement.hash)
                && image.len() <= room
            {
                room -= image.len();
                frame.pictures.push((placement, image));
            }
        }
        let mut cells = 0usize;
        let kept = frame
            .screen
            .lines
            .iter()
            .rev()
            .take_while(|line| {
                cells = cells.saturating_add(line.styles.len().max(line.text.len()));
                cells <= 160_000
            })
            .count();
        let omitted = frame.screen.lines.len() - kept;
        frame.screen.lines.drain(..omitted);
        frame.screen.cursor.1 = frame.screen.cursor.1.saturating_sub(omitted);
        frame.pictures.retain_mut(|(placement, _)| {
            let Some(row) = placement.row.checked_sub(omitted) else {
                return false;
            };
            placement.row = row;
            true
        });
        let bytes = postcard::to_allocvec(&frame).ok()?;
        self.revision = Some(revision);
        self.cursor = cursor;
        Some(bytes)
    }
}

#[derive(Default)]
struct State {
    frame: Frame,
    revision: u64,
    screen: Arc<Screen>,
    input: Vec<Vec<u8>>,
}

/// One grid, held by this window alone.
#[derive(Default)]
pub struct Grid(Mutex<State>);

impl Grid {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replace the presented frame, retaining any reports the widget has
    /// yet to read. There can be several frames between two paints.
    pub fn receive(&self, bytes: &[u8]) {
        let Ok(mut frame) = postcard::from_bytes::<Frame>(bytes) else {
            return;
        };
        let mut state = self.state();
        state.screen = Arc::new(std::mem::take(&mut frame.screen));
        let mut events = std::mem::take(&mut state.frame.events);
        events.append(&mut frame.events);
        frame.events = events;
        state.frame = frame;
        state.revision = state.revision.wrapping_add(1);
    }

    fn send(&self, input: &Input) {
        if let Ok(bytes) = postcard::to_allocvec(input) {
            self.state().input.push(bytes);
        }
    }

    /// Input in delivery order, once per window turn.
    pub fn take_input(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.state().input)
    }
}

impl Keys for Grid {
    fn key(&self, key: Key, text: Option<&str>, held: Held) {
        self.send(&Input::Key(key, text.map(str::to_owned), held));
    }
    fn text(&self, text: &str) {
        self.send(&Input::Text(text.to_owned()));
    }
    fn paste(&self, text: &str) {
        self.send(&Input::Paste(text.to_owned()));
    }
    fn focus(&self, focused: bool) {
        self.send(&Input::Focus(focused));
    }
    fn mouse(&self, button: Button, pressed: bool, held: Held, col: usize, row: usize) -> bool {
        if !self.modes().mouse_report {
            return false;
        }
        self.send(&Input::Mouse(button, pressed, held, col, row));
        true
    }
}

impl Session for Grid {
    fn screen(&self) -> Arc<Screen> {
        self.state().screen.clone()
    }
    fn modes(&self) -> Modes {
        self.state().frame.modes
    }
    fn revision(&self) -> u64 {
        self.state().revision
    }
    fn resize(&self, cols: u16, rows: u16) {
        self.send(&Input::Size(cols, rows));
    }
    fn selection_text(&self, anchor: GridPos, cursor: GridPos) -> Option<String> {
        let selection = GridSelection { anchor, cursor };
        if selection.is_collapsed() {
            return None;
        }
        let screen = self.screen();
        let rows: Vec<_> = screen
            .lines
            .iter()
            .enumerate()
            .filter_map(|(row, line)| {
                let (from, to) =
                    selection.span_on(row, line.styles.len().max(line.text.chars().count()))?;
                let selected: String = line
                    .text
                    .chars()
                    .skip(from)
                    .take(to.saturating_sub(from))
                    .collect();
                Some(selected.trim_end().to_owned())
            })
            .collect();
        Some(rows.join("\n"))
    }
    fn placements(&self) -> Vec<Placement> {
        self.state()
            .frame
            .pictures
            .iter()
            .map(|(placement, _)| placement.clone())
            .collect()
    }
    fn image_bytes(&self, hash: &str) -> Option<Vec<u8>> {
        self.state()
            .frame
            .pictures
            .iter()
            .find(|(p, _)| p.hash == hash)
            .map(|(_, bytes)| bytes.clone())
    }
    fn events(&self, since: u64) -> (Vec<SessionEvent>, u64) {
        let events = std::mem::take(&mut self.state().frame.events);
        let cursor = since.saturating_add(events.len() as u64);
        (events, cursor)
    }
    fn public_link(&self, url: &str) -> bool {
        self.state().frame.links.iter().any(|link| link == url)
    }
    fn ended(&self) -> bool {
        self.state().frame.ended
    }
    fn allow_clipboard(&self, allow: bool) {
        self.send(&Input::Clipboard(allow));
    }
}
