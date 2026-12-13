//! Shared hosting mechanics for tilolang views drawn on a [`WidgetSurface`]: the instance, its
//! widget tree, the store watch, and the turn/commit/draw/press lifecycle shared by [`ShellPart`]
//! and [`PartView`].

use std::time::{Duration, Instant};

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::NoticeKind;
use tilo_session_core::surface::{ShellSurface, SurfaceOutput};
use tilo_session_core::surfaces::Published;
use tilolang_tilo::host::Host;
use tilolang_tilo::instance::Instance;
use tilolang_tilo::resources::Watch;

use crate::platform::surfaces::WidgetSurface;

/// How often an instance and its window may answer each other in one frame before the frame is
/// drawn as it is: a press, the invocation it asked for, the answer, the next view run.
pub(super) const EXCHANGES: usize = 8;

/// A tilolang [`Instance`] paired with the [`WidgetSurface`] that draws its window, the store
/// [`Watch`] for changes written to its record, and the compositor press serial being answered.
pub(super) struct TilolangSurfaceHost {
    pub(super) instance: Instance,
    pub(super) widgets: WidgetSurface,
    pub(super) moved: Watch,
    pub(super) press: Option<u32>,
}

impl TilolangSurfaceHost {
    pub(super) fn new(instance: Instance, widgets: WidgetSurface, moved: Watch) -> Self {
        Self {
            instance,
            widgets,
            moved,
            press: None,
        }
    }

    /// Hand the hosted window to `change`, which says whether it changed what the window shows:
    /// only then does the next frame lay the tree out again, so a turn that brought nothing does
    /// no work. Without a window, nothing changed.
    pub(super) fn change_window(&mut self, change: impl FnOnce(&mut AppWindow) -> bool) -> bool {
        self.widgets.host_mut().change_root(|root| {
            root.as_any_mut()
                .and_then(|any| any.downcast_mut::<AppWindow>())
                .is_some_and(change)
        })
    }

    pub(super) fn window_ref(&self) -> Option<&AppWindow> {
        self.widgets
            .host()
            .root_widget()
            .as_any()?
            .downcast_ref::<AppWindow>()
    }

    /// Whether the window holds something for the instance it has not sent.
    pub(super) fn owes(&self) -> bool {
        self.window_ref().is_some_and(AppWindow::owes)
    }

    /// Whether the store watch holds changes this host has not drawn yet.
    pub(super) fn record_moved(&self) -> bool {
        !self.moved.peek().is_empty()
    }

    /// Capture the compositor's current press serial when handling input; optionally note it on
    /// the UI press tracker so popovers anchor to the pressed control.
    pub(super) fn took_press(&mut self, note_ui: bool) {
        if let Some(press) = tilo_session_core::surface::handled_press() {
            self.press = Some(press);
            if note_ui {
                tilo_ui_base::press::note(press);
            }
        }
    }

    /// Take the pending press serial, falling back to the ambient handled press.
    pub(super) fn take_press(&mut self) -> Option<u32> {
        self.press
            .take()
            .or_else(tilo_session_core::surface::handled_press)
    }

    /// Write what the instance planned to the store and bring the instance up to date with it.
    /// Returns `Some(sync_duration)` if anything was written, or `None` if nothing moved.
    pub(super) fn commit(&mut self) -> Option<Duration> {
        self.instance.commit_planned();
        if self.moved.peek().is_empty() {
            return None;
        }
        let _ = self.moved.take();
        let at = Instant::now();
        self.instance.sync();
        Some(at.elapsed())
    }

    /// Drain notices and any failure message from the hosted window.
    pub(super) fn take_notices(&mut self) -> (Vec<(NoticeKind, String)>, Option<String>) {
        let mut heard = None;
        self.change_window(|window| {
            heard = Some((window.take_notices(), window.failed().map(str::to_owned)));
            false
        });
        heard.unwrap_or_default()
    }

    /// Draw a frame of the widget tree and report `(drew, revision_changed, elapsed)`.
    pub(super) fn draw_surface(&mut self) -> (bool, bool, Duration) {
        let before = Published::revision(&self.widgets);
        let started = Instant::now();
        let drew = self.widgets.prepare_frame();
        let changed = Published::revision(&self.widgets) != before;
        (drew, changed, started.elapsed())
    }

    pub(super) fn person_changed(&mut self) {
        self.instance.person_changed();
    }

    pub(super) fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        self.widgets.set_theme(theme);
    }
}

/// Compute the tightest bounding box `(x, y, width, height)` across `outputs` and the display
/// scale at its center.
pub(super) fn outputs_bounds(outputs: &[SurfaceOutput]) -> Option<((i32, i32, u32, u32), f64)> {
    let (x0, y0, x1, y1) = outputs
        .iter()
        .map(|output| {
            let (x, y, w, h) = output.rect;
            (x, y, x.saturating_add(w), y.saturating_add(h))
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
    let (Ok(width), Ok(height)) = (
        u32::try_from(x1.saturating_sub(x0)),
        u32::try_from(y1.saturating_sub(y0)),
    ) else {
        return None;
    };
    let scale = SurfaceOutput::scale_at(
        outputs,
        (
            f64::from(x0) + f64::from(width) / 2.0,
            f64::from(y0) + f64::from(height) / 2.0,
        ),
    );
    Some(((x0, y0, width, height), scale))
}

/// Load platform packages into `host`, skipping any app listed in `skip`. When `record_failures`
/// is true, failed loads are logged at error level and recorded via `app_failed`.
pub(super) fn load_platform_packages(host: &Host, skip: &[&str], record_failures: bool) {
    match tilolang_tilo::platform::platform_packages() {
        Ok(packages) => {
            for meta in packages {
                if skip.contains(&meta.app.as_str()) {
                    continue;
                }
                let app = meta.app.clone();
                if let Err(error) = host.runtime().load_foreign(meta) {
                    if record_failures {
                        tracing::error!(%app, %error, "a platform package did not load");
                        host.runtime().app_failed(&app, error.to_string());
                    } else {
                        tracing::warn!(%app, %error, "a platform package did not load");
                    }
                }
            }
        }
        Err(why) => {
            if record_failures {
                tracing::error!(why, "the platform's packages do not read");
            }
        }
    }
}
