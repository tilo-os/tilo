//! The shell's share of an app's open, for a benchmark of the instructions it takes: a part of
//! the shipped shell at rest, and the frames it draws once the session publishes the window an
//! open just mapped, in the layout and among the session's windows as a session publishes it.
//! Those frames are what the session's loop draws between mapping a window and presenting it, so
//! their cost is part of every open.

#![allow(
    clippy::expect_used,
    reason = "a benchmark fixture fails rather than measure a shell that could not stand"
)]

use super::{
    LayoutPlaceReading, LayoutReading, LayoutRowReading, LayoutStripReading,
    LayoutWorkspaceReading, SessionLink, ShellIdentity, ShellPart,
};
use std::rc::Rc;
use tilo_session_core::surface::ShellSurface as _;

/// The most frames a placement may draw before it is taken as never settling.
const MOST_FRAMES: usize = 32;

/// A window of the shell's one workspace: its key, its title, its app and whether it is in front.
struct Open {
    key: &'static str,
    title: &'static str,
    app: &'static str,
    focused: bool,
}

/// A shell part of the shipped shell at rest, with the windows the session published to it.
pub struct ShellAtRest {
    part: ShellPart,
    link: Rc<SessionLink>,
    windows: Vec<Open>,
    _settled: tilo_ui_base::motion::testing::Settled,
}

impl Open {
    /// The window as the session publishes it among its windows.
    fn window(&self) -> serde_json::Value {
        let mut window = tilo_device_surfaces::windows::Window::default();
        self.key.clone_into(&mut window.key);
        self.title.clone_into(&mut window.title);
        self.app.clone_into(&mut window.origin_app);
        "Main".clone_into(&mut window.strip);
        "Home".clone_into(&mut window.workspace);
        "1".clone_into(&mut window.workspace_key);
        window.focused = self.focused;
        serde_json::to_value(window).expect("a window writes as JSON")
    }

    /// The strip the window stands in, on the shell's one row.
    fn strip(&self) -> LayoutStripReading {
        LayoutStripReading {
            key: format!("s{}", self.key),
            workspace: "1".to_owned(),
            row: "r1".to_owned(),
            width: 500,
            active: format!("p{}", self.key),
            ..LayoutStripReading::default()
        }
    }

    /// The place the window is in its strip.
    fn place(&self) -> LayoutPlaceReading {
        LayoutPlaceReading {
            key: format!("p{}", self.key),
            strip: format!("s{}", self.key),
            shows: self.app.to_owned(),
            title: self.title.to_owned(),
            name: format!("{} — Notes", self.title),
            ..LayoutPlaceReading::default()
        }
    }
}

impl ShellAtRest {
    /// The shipped shell on one 1280×800 output, every motion read at rest, with two windows on
    /// its one row, drawn until it draws nothing more.
    #[must_use]
    pub fn new() -> Self {
        Self::with(vec![
            Open {
                key: "11",
                title: "Release planning",
                app: "so.tilo.notes",
                focused: true,
            },
            Open {
                key: "12",
                title: "Inbox",
                app: "so.tilo.mail",
                focused: false,
            },
        ])
    }

    /// The shipped shell as a session that just started shows it: no window open yet.
    #[must_use]
    pub fn empty() -> Self {
        Self::with(Vec::new())
    }

    fn with(windows: Vec<Open>) -> Self {
        let settled = tilo_ui_base::motion::testing::settled();
        let packages = super::compile_shell().expect("the shipped shell compiles");
        let app = packages
            .last()
            .expect("the shell compiles last")
            .meta
            .app
            .clone();
        let link = Rc::new(SessionLink::default());
        for (resource, ty) in tilolang_tilo::platform::platform_roots() {
            link.publish_reading(&resource, &ty, serde_json::json!({}));
        }
        link.publish_reading(
            "session:time",
            "so.tilo.device#Time",
            serde_json::json!({ "clock": "4:28 PM" }),
        );
        link.publish_reading(
            super::OVERLAYS,
            "so.tilo.device#Overlays",
            serde_json::json!({
                "stack": [],
                "here": "none",
                "switcher_revealed": false,
                "switcher_scope": "workspace",
            }),
        );
        let mut part = ShellPart::new(
            ShellIdentity {
                app: &app,
                packages,
                person: "Pat",
                link: Rc::clone(&link),
                seed: true,
                kept_elsewhere: false,
                record_ready: true,
                store: tilolang_tilo::resources::ResourceStore::in_memory(),
            },
            1.0,
            std::sync::Arc::new(|| {}),
            None,
        );
        part.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
            rect: (0, 0, 1280, 800),
            scale: 1.0,
        }]);
        part.set_display(Some(("HEADLESS-1".to_owned(), (0, 0, 1280, 800))), 1.0);
        let mut shell = Self {
            part,
            link,
            windows,
            _settled: settled,
        };
        shell.publish();
        shell.settle();
        shell
    }

    /// Publish the layout and the session's windows as they stand: each window in a strip of its
    /// own on the one row, the one in front last.
    fn publish(&self) {
        let front = self
            .windows
            .iter()
            .find(|open| open.focused)
            .map(|open| format!("s{}", open.key))
            .unwrap_or_default();
        self.link.publish_layout(LayoutReading {
            person: "Pat".to_owned(),
            front,
            rows: vec![LayoutRowReading {
                key: "r1".to_owned(),
                workspace: "1".to_owned(),
                name: "Main".to_owned(),
                current: true,
                ..LayoutRowReading::default()
            }],
            workspaces: vec![LayoutWorkspaceReading {
                key: "1".to_owned(),
                name: "Home".to_owned(),
                current: true,
                home: String::new(),
            }],
            strips: self.windows.iter().map(Open::strip).collect(),
            places: self.windows.iter().map(Open::place).collect(),
            ..LayoutReading::default()
        });
        let all: Vec<serde_json::Value> = self.windows.iter().map(Open::window).collect();
        self.link.publish_reading(
            "session:windows",
            "so.tilo.device#Windows",
            serde_json::json!({ "all": all }),
        );
    }

    /// Draw frames until one draws nothing: how many drew.
    fn settle(&mut self) -> usize {
        let mut drew = 0;
        while drew < MOST_FRAMES && self.part.prepare_frame() {
            drew = drew.saturating_add(1);
        }
        drew
    }

    /// The session publishes the window an open just mapped, in front in a strip of its own, and
    /// the shell draws the frames that place it until it draws nothing more: how many frames
    /// drew.
    pub fn place_window(&mut self) -> usize {
        for open in &mut self.windows {
            open.focused = false;
        }
        self.windows.push(Open {
            key: "13",
            title: "Q3 plan",
            app: "so.tilo.notes",
            focused: true,
        });
        self.publish();
        self.settle()
    }

    /// A frame of the shell at rest, which nothing changed: what every pass of the session's loop
    /// asks of it.
    pub fn idle_frame(&mut self) -> bool {
        self.part.prepare_frame()
    }
}

impl Default for ShellAtRest {
    fn default() -> Self {
        Self::new()
    }
}
