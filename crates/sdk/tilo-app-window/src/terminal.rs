//! The window's side of a terminal: the sessions its `ui.Terminal` nodes read.
//!
//! A terminal's grid, its pty and its key table are the engine's, and the engine installs itself
//! as the toolkit's [`ui::terminal::Engine`], so what a window does is hand its nodes the table
//! of sessions the engine keeps, as a page is shown with its engine. The table is made again
//! whenever a session was opened or released.

use std::collections::HashMap;
use std::sync::Arc;

use tilo_render_protocol::patch::ToApp;
use tilo_ui_base::{key_input::Inputs, key_input::Keys};
pub use ui::terminal::hosted::Publisher;
use ui::terminal::{Palette, Sessions, hosted::Grid};

/// The sessions a window holds, as the handles `ui.Terminal` reads: rebuilt when a session was
/// registered or released.
pub struct Handles {
    generation: Option<u64>,
    sessions: Arc<Sessions>,
    inputs: Arc<Inputs>,
    pub(crate) hosted: bool,
    remote: HashMap<String, Arc<Grid>>,
}

impl Default for Handles {
    fn default() -> Self {
        Self {
            hosted: false,
            remote: HashMap::new(),
            generation: None,
            sessions: Arc::new(HashMap::new()),
            inputs: Arc::new(HashMap::new()),
        }
    }
}

/// Restore the enclosing window even when a nested component failed to build.
pub(crate) struct WindowSessions(Option<Arc<Sessions>>);

impl Drop for WindowSessions {
    fn drop(&mut self) {
        ui::terminal::set_window_sessions(self.0.take());
    }
}

impl Handles {
    /// Both building a grid and retargeting one in place resolve a session by id.
    pub(crate) fn enter(&mut self, node: &crate::UiNode) -> WindowSessions {
        let previous = WindowSessions(ui::terminal::window_sessions());
        let mut sessions = if self.hosted {
            Arc::default()
        } else {
            self.now()
        };
        if let Some(crate::Value::Text(id)) = node.props.get("session")
            && !id.is_empty()
            && self.hosted
        {
            let grid = self.remote.entry(id.clone()).or_default();
            Arc::make_mut(&mut sessions).insert(id.clone(), grid.clone());
        }
        ui::terminal::set_window_sessions(Some(sessions));
        previous
    }

    /// The handles now, made again from the engine when its set of sessions changed.
    pub fn now(&mut self) -> Arc<Sessions> {
        self.refresh();
        Arc::clone(&self.sessions)
    }

    /// Where each session's keys go now: the same handles, by the id a view names.
    pub fn inputs(&mut self) -> Arc<Inputs> {
        self.refresh();
        Arc::clone(&self.inputs)
    }

    /// A frame can arrive in the same batch that first describes its grid.
    pub(crate) fn receive(&mut self, id: String, frame: &[u8]) {
        if self.hosted {
            self.remote.entry(id).or_default().receive(frame);
        }
    }

    pub(crate) fn send(&mut self, out: &mut Vec<ToApp>) {
        self.remote.retain(|session, grid| {
            if Arc::strong_count(grid) == 1 {
                return false;
            }
            out.extend(grid.take_input().into_iter().map(|input| ToApp::Terminal {
                session: session.clone(),
                input,
            }));
            true
        });
    }

    fn refresh(&mut self) {
        let Some(engine) = ui::terminal::engine() else {
            return;
        };
        let generation = engine.revision();
        if self.generation == Some(generation) {
            return;
        }
        let sessions: Sessions = engine.sessions();
        let mut inputs = Inputs::new();
        for (id, session) in &sessions {
            let handle = Arc::clone(session);
            let keys: Arc<dyn Keys> = handle;
            inputs.insert(id.clone(), keys);
        }
        self.generation = Some(generation);
        self.sessions = Arc::new(sessions);
        self.inputs = Arc::new(inputs);
    }
}

/// The palette a terminal draws with, from the theme's own terminal colours.
#[must_use]
pub fn palette(theme: &tilo_ui_base::Theme) -> Palette {
    Palette::from_theme(theme)
}
