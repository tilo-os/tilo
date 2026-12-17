//! Reading leaves the type and page breaks in place. Only the space around
//! the page changes when the controls recede.
use super::{
    Column, ElementState, Frame, Instant, MouseButton, NavShell, Point, Rect, Widget, WindowEvent,
};
use tilo_ui_base::motion::{CROSS_FADE, Presence, frame_now};
use tilo_ui_base::tokens::MotionSource;
use tilo_ui_base::widget::capability::{ReadingNavigation, ReadingSurface, capability};
use vello::peniko::{Color, Fill};
use winit::keyboard::ModifiersState;

const DELAY: std::time::Duration = std::time::Duration::from_secs(4);

pub(super) struct ReadingControls {
    page: Option<Rect>,
    pub(super) deadline: Option<Instant>,
    pub(super) hidden: Presence,
    // Keep asking for a frame until paint itself has sampled the resting
    // opacity. The fade can finish between two frames on a busy window.
    pub(super) needs_frame: bool,
    hovering: bool,
    revealing: bool,
}

impl Default for ReadingControls {
    fn default() -> Self {
        Self {
            page: None,
            deadline: None,
            hidden: Presence::closed(),
            needs_frame: false,
            hovering: false,
            revealing: false,
        }
    }
}

fn surface(widget: &dyn Widget, column: Rect, hidden: bool) -> Option<(Rect, Color, bool)> {
    if let Some(reader) = capability::<dyn ReadingSurface>(widget) {
        let (page, paper) = reader.reading_surface()?;
        let paper_bounds = if hidden {
            column
        } else {
            Rect::new(column.x0, page.y0, column.x1, page.y1).intersect(column)
        };
        reader.set_reading_paper(paper_bounds);
        return Some((page, paper, reader.take_reading_toggle()));
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        if found.is_none() {
            found = surface(child, column, hidden);
        }
    });
    found
}

impl NavShell {
    pub(super) fn paint_reading(&mut self, f: &mut Frame<'_>) {
        self.paint_dirty |= self.reading.needs_frame;
        let reading = self.inputs.borrow().kind == super::ContentKind::Reading
            && self.geometry.open_drawer().is_none()
            && self.modal_capture().is_none()
            && self.notice.get().is_none();
        let column = self.geometry.column(Column::Content).intersect(self.rect);
        let Some((page, paper, toggle)) = reading
            .then(|| surface(self.content.as_ref(), column, self.reading.hidden.is_open()))
            .flatten()
            .filter(|(page, _, _)| page.area() > 0.0 && self.rect.contains(page.center()))
        else {
            self.reading = ReadingControls::default();
            return;
        };
        let now = frame_now();
        self.reading_page(page, toggle, now);
        self.reading.needs_frame = self.reading.hidden.is_moving(now);
        let opacity = super::unit_f32(self.reading.hidden.progress(now));
        if opacity <= 0.0 {
            return;
        }
        // Never reflow a passage under the reader. Fill only the margins
        // and controls around it, leaving a docked contents list intact.
        let mut path = vello::kurbo::BezPath::new();
        use vello::kurbo::Shape as _;
        path.extend(column.path_elements(0.1));
        let radius = if page.width() < column.width() {
            f64::from(f.theme.tokens.radii.panel)
        } else {
            0.0
        };
        // Overlap the antialiased edge by a point so the old card's
        // corners don't leave a hairline on the paper.
        let aperture = if radius > 0.0 { page.inset(-1.0) } else { page };
        path.extend(aperture.to_rounded_rect(radius).path_elements(0.1));
        f.scene.fill(
            Fill::EvenOdd,
            f.transform,
            paper.with_alpha(opacity),
            None,
            &path,
        );
    }

    fn reading_page(&mut self, page: Rect, toggle: bool, now: Instant) {
        if self.reading.page.replace(page).is_none() {
            self.reading.deadline = Some(now + DELAY);
        }
        if toggle {
            self.reading_controls(!self.reading.hidden.is_open(), now);
        }
    }

    fn reading_controls(&mut self, hidden: bool, now: Instant) {
        let controls = &mut self.reading;
        controls.deadline = (!hidden && !controls.hovering).then_some(now + DELAY);
        if controls.hidden.is_open() != hidden {
            controls.hidden.show(
                hidden,
                CROSS_FADE,
                self.layout_theme.motion(),
                MotionSource::Pointer,
                now,
            );
            controls.needs_frame = true;
        }
    }

    pub(super) fn reading_timeout(&mut self, now: Instant) -> bool {
        if self.reading.deadline.is_some_and(|at| at <= now) {
            self.reading_controls(true, now);
            return true;
        }
        false
    }

    pub(super) fn reading_input(
        &mut self,
        event: &WindowEvent,
        scale: f64,
        modifiers: ModifiersState,
    ) -> bool {
        let Some(page) = self.reading.page else {
            return false;
        };
        let now = tilo_clock::time::now();
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / scale, position.y / scale);
                // Touch emulation moves the pointer out of the window after a
                // tap. Only an actual control area can keep the bars visible.
                // A layout pass can replay a stationary pointer. Only a
                // real move into a toolbar should reveal it. The blank
                // margins beside a centred page belong to the book.
                if p == self.last_cursor {
                    return false;
                }
                let over = self.rect.contains(p) && (p.y < page.y0 || p.y >= page.y1);
                if over || self.reading.hovering {
                    self.reading.hovering = over;
                    self.reading_controls(false, now);
                }
            }
            WindowEvent::CursorLeft { .. } if self.reading.hovering => {
                self.reading.hovering = false;
                self.reading_controls(false, now);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if ReadingNavigation::from_key(&event.logical_key, modifiers).is_none() {
                    self.reading_controls(false, now);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if *state == ElementState::Released {
                    return std::mem::take(&mut self.reading.revealing);
                }
                let outside = !page.contains(self.last_cursor);
                if self.reading.hidden.is_open() && outside {
                    self.reading.revealing = true;
                    self.reading_controls(false, now);
                    return true;
                }
                if outside {
                    self.reading_controls(false, now);
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::synthetic_input::{
        cursor_moved, mouse_press, mouse_release, mouse_wheel, named_key,
    };
    use winit::keyboard::NamedKey;

    #[test]
    fn closing_contents_preserves_both_ways_out_of_the_document() {
        let mut shell = NavShell::new().on_back(|| true, || {});
        {
            let mut inputs = shell.inputs.borrow_mut();
            inputs.has_sidebar = true;
            inputs.kind = crate::ContentKind::Reading;
            inputs.sidebar_collapse = crate::SidebarCollapse::Drawer;
        }
        shell.set_sidebar_open(false);
        for width in [360.0, 1440.0] {
            shell.geometry = crate::layout::plan_columns(&shell.inputs.borrow(), width, 700.0);
            let bar = shell.window_toolbar();
            assert_eq!(bar.sidebar, Some(false));
            assert!(shell.geometry.toggle.area() > 0.0);
            assert!(shell.geometry.back.area() > 0.0);
            assert!(shell.geometry.toggle.intersect(shell.geometry.back).area() <= 0.0);
        }
    }

    #[test]
    fn reading_keeps_the_controls_away_until_the_person_asks_for_them() {
        let mut shell = NavShell::new();
        shell.rect = Rect::new(0.0, 0.0, 360.0, 600.0);
        let page = Rect::new(0.0, 56.0, 360.0, 536.0);
        shell.reading_page(page, false, tilo_clock::time::now());
        shell.reading_input(&cursor_moved(140.0, 30.0), 1.0, ModifiersState::empty());
        assert!(shell.next_wake_deadline().is_none());
        shell.reading_input(&cursor_moved(180.0, 190.0), 1.0, ModifiersState::empty());
        let due = shell
            .next_wake_deadline()
            .expect("leaving the controls starts the wait");
        shell.reading_input(&mouse_wheel(0.0, -1.0), 1.0, ModifiersState::empty());
        assert_eq!(shell.next_wake_deadline(), Some(due));
        assert!(shell.serve_deadline(due));
        for key in [
            NamedKey::PageDown,
            NamedKey::Home,
            NamedKey::End,
            NamedKey::Enter,
        ] {
            shell.reading_input(&named_key(key), 1.0, ModifiersState::empty());
            assert!(shell.reading.hidden.is_open());
        }
        shell.reading_input(&named_key(NamedKey::Space), 1.0, ModifiersState::SHIFT);
        assert!(shell.reading.hidden.is_open());
        shell.last_cursor = Point::new(180.0, 30.0);
        shell.reading_input(&cursor_moved(180.0, 30.0), 1.0, ModifiersState::empty());
        assert!(
            shell.reading.hidden.is_open(),
            "a pointer replay leaves the bars hidden"
        );
        shell.last_cursor = Point::new(180.0, 190.0);
        // The reader takes the press even when controls are hidden. It can
        // still turn into a selection until the person lifts their finger.
        assert!(!shell.reading_input(&mouse_press(), 1.0, ModifiersState::empty()));
        assert!(!shell.reading_input(&mouse_release(), 1.0, ModifiersState::empty()));
        assert!(shell.reading.hidden.is_open());
        shell.reading_page(page, true, due);
        assert!(!shell.reading.hidden.is_open());
        shell.reading_page(page, true, due);
        shell.reading_input(&cursor_moved(-1.0, -1.0), 1.0, ModifiersState::empty());
        assert!(shell.reading.hidden.is_open());
        assert!(shell.next_wake_deadline().is_none());
        shell.reading_page(page, true, due);
        shell.reading_input(&cursor_moved(-1.0, -1.0), 1.0, ModifiersState::empty());
        let next = shell.next_wake_deadline().unwrap();
        assert!(shell.serve_deadline(next));
        shell.reading_input(&named_key(NamedKey::Tab), 1.0, ModifiersState::empty());
        assert!(!shell.reading.hidden.is_open());
    }
}
