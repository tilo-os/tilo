//! A row a list takes in is a control a reader lists the frame it is drawn: what a screen reader,
//! an agent or a test reads of the window names it while the rows around it still glide.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::rc::Rc;

use tilo_session::platform::surfaces::{Placement, WidgetSurface};
use tilo_session_core::surface::ShellSurface as _;
use tilo_session_core::surfaces::Published as _;
use tilo_ui_base::collection_transition::ListModelChange;
use ui::widget::{ListModel, VirtualList};

/// Names a list shows, and the changes to them it has not taken yet: the rows a host's model
/// hands its list, as an app's rows arrive in a window.
#[derive(Default)]
struct Names {
    shown: Vec<String>,
    changes: Vec<ListModelChange<String>>,
}

#[derive(Clone)]
struct Rows(Rc<RefCell<Names>>);

impl ListModel for Rows {
    type Key = String;

    fn len(&self) -> usize {
        self.0.borrow().shown.len()
    }

    fn key_at(&self, index: usize) -> Option<String> {
        self.0.borrow().shown.get(index).cloned()
    }

    fn index_of(&self, key: &String) -> Option<usize> {
        self.0.borrow().shown.iter().position(|name| name == key)
    }

    fn poll_changes(&mut self) -> Vec<ListModelChange<String>> {
        std::mem::take(&mut self.0.borrow_mut().changes)
    }

    fn needs_poll(&self) -> bool {
        !self.0.borrow().changes.is_empty()
    }
}

/// Whether `host` lists a control named `name`.
fn lists(host: &mut WidgetSurface, name: &str) -> bool {
    host.controls().iter().any(|control| control.name == name)
}

#[test]
fn a_row_a_list_takes_in_is_listed_the_frame_it_is_drawn() {
    let names = Rc::new(RefCell::new(Names {
        shown: vec!["Alpha".to_owned(), "Delta".to_owned()],
        changes: Vec::new(),
    }));
    let list = VirtualList::new(Rows(Rc::clone(&names)), 36.0, |model: &Rows, index, _| {
        let name = model.key_at(index).unwrap_or_default();
        Box::new(ui::widget::Button::new(&name, &name)) as ui::widget::Element
    });
    let mut host = WidgetSurface::new(
        Box::new(list),
        Placement {
            origin: (0, 0),
            size: (320, 240),
            scale: 1.0,
        },
        false,
    );
    host.relayout();
    let _ = host.prepare_frame();
    host.wait_drawn();
    assert!(
        lists(&mut host, "Alpha"),
        "the list's rows are its controls"
    );

    // A row comes in between the two: the rows after it glide down to make room for it.
    {
        let mut names = names.borrow_mut();
        names.shown.insert(1, "Charlie".to_owned());
        names
            .changes
            .push(ListModelChange::RowsInserted { index: 1, count: 1 });
    }
    let mut frames = 0;
    while !lists(&mut host, "Charlie") {
        assert!(
            host.prepare_frame(),
            "a frame draws the row the list took in"
        );
        host.wait_drawn();
        frames += 1;
        assert!(
            frames <= 1,
            "the row is listed with the frame that draws it"
        );
    }
    assert!(lists(&mut host, "Delta"), "the rows after it stay listed");
}
