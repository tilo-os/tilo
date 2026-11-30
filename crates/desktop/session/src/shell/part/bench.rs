//! The shell's share of an app's open, for a benchmark of the instructions it takes: a part of
//! the shipped shell at rest with two windows, and the frames it draws once the session publishes
//! a third, the window an open just mapped. Those frames are what the session's loop draws between
//! mapping a window and presenting it, so their cost is part of every open.

#![allow(
    clippy::expect_used,
    reason = "a benchmark fixture fails rather than measure a shell that could not stand"
)]

use super::{
    LayoutReading, LayoutRowReading, LayoutWorkspaceReading, SessionLink, ShellIdentity, ShellPart,
};
use std::rc::Rc;
use tilo_session_core::surface::ShellSurface as _;

/// The most frames a placement may draw before it is taken as never settling.
const MOST_FRAMES: usize = 32;

/// A shell part of the shipped shell at rest, with the windows the session published to it.
pub struct ShellAtRest {
    part: ShellPart,
    link: Rc<SessionLink>,
    windows: Vec<serde_json::Value>,
    _settled: tilo_ui_base::motion::testing::Settled,
}

/// A window of the shell's one workspace, as the session publishes it.
fn window(key: &str, title: &str, app: &str, focused: bool) -> serde_json::Value {
    let mut window = tilo_device_surfaces::windows::Window::default();
    key.clone_into(&mut window.key);
    title.clone_into(&mut window.title);
    app.clone_into(&mut window.origin_app);
    "Main".clone_into(&mut window.strip);
    "Home".clone_into(&mut window.workspace);
    "1".clone_into(&mut window.workspace_key);
    window.focused = focused;
    serde_json::to_value(window).expect("a window writes as JSON")
}

impl ShellAtRest {
    /// The shipped shell on one 1280×800 output, every motion read at rest, with two windows on
    /// its one row, drawn until it draws nothing more.
    #[must_use]
    pub fn new() -> Self {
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
        link.publish_layout(LayoutReading {
            person: "Pat".to_owned(),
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
            ..LayoutReading::default()
        });
        let windows = vec![
            window("11", "Release planning", "so.tilo.notes", true),
            window("12", "Inbox", "so.tilo.mail", false),
        ];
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
        shell.publish_windows();
        shell.settle();
        shell
    }

    fn publish_windows(&self) {
        self.link.publish_reading(
            "session:windows",
            "so.tilo.device#Windows",
            serde_json::json!({ "all": self.windows }),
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

    /// The session publishes the window an open just mapped, focused, and the shell draws the
    /// frames that place it until it draws nothing more: how many frames drew.
    pub fn place_window(&mut self) -> usize {
        for window in &mut self.windows {
            window["focused"] = serde_json::json!(false);
        }
        self.windows
            .push(window("13", "Q3 plan", "so.tilo.notes", true));
        self.publish_windows();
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
