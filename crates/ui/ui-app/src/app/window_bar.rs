//! The window bar's own controls for an app: its search in place and its
//! History control.
//!
//! The shell draws one bar per window, and its search and History control
//! act on the window's app. For an app shown in a region of the shell's
//! scene the window reaches the app's widgets itself
//! ([`crate::widget::SearchableWindow`]); an app in a process of its own is
//! reached over its shell connection. The app says what its window offers
//! ([`WindowOffer`]: what the search acts on in place, the open search's
//! count, the History control) and the bar sends what the person did
//! ([`ToolbarEvent::Search`], [`ToolbarEvent::SearchStep`],
//! [`ToolbarEvent::SearchClose`], [`ToolbarEvent::History`]), which this
//! runs on the app's widgets with the same [`SearchDriver`] the window uses
//! and on the app's History API. Either way the app draws neither control
//! itself: its header drops the button that opens its search
//! ([`crate::widget::WindowHeader::set_window_presents_search`]) and its
//! History draws no toggle of its own.

use crate::widget::FindAbilities;
use crate::widget::InPlace;
use crate::widget::SearchDriver;
use crate::window_toolbar::{SearchOffer, WindowOffer};
use crate::window_toolbar::{SearchOpening, ToolbarEvent};

use super::App;

/// The app's side of its window bar's search and History control.
#[cfg_attr(
    not(feature = "native"),
    expect(
        dead_code,
        reason = "the bar's search and History reach an app only through the native runner"
    )
)]
#[derive(Debug, Default)]
pub(crate) struct WindowBarRuntime {
    /// The window's bar presents search and History for this app.
    presents: bool,
    /// What the app's widgets offer the window's search, and what their
    /// document's find offers beyond matching; `None` until it is looked at
    /// again after the widget tree changed.
    offer: Option<(SearchOffer, crate::widget::FindAbilities)>,
    /// The search the bar opened on this app in its own process.
    driver: SearchDriver,
    query: String,
    /// The find options the bar's search runs under (its options' Match
    /// case, Whole word, mode); the defaults on each opening.
    options: crate::widget::FindOptions,
    /// The last find the app's document ran on its own that the search took
    /// over, for the bar's field to show.
    adopted: Option<crate::window_toolbar::AdoptedQuery>,
    /// What the shell was last told on this connection.
    sent: Option<WindowOffer>,
    /// The app declared window-bar parts when last looked at: its History
    /// then stands in the bar, not in a band above it.
    parts_declared: bool,
    /// The serial of the newest input the window handled, once it handled one.
    handled_input: Option<u32>,
}

impl WindowBarRuntime {
    /// Whether the window handled the input with the serial `serial`: serials grow by one per
    /// event and wrap.
    pub(super) fn handled(&self, serial: u32) -> bool {
        self.handled_input
            .is_some_and(|handled| handled.wrapping_sub(serial) < 1 << 31)
    }
}

impl WindowBarRuntime {
    /// Whether the window's bar presents search and History for the app.
    pub(crate) fn presents(&self) -> bool {
        self.presents
    }

    /// Note whether the app declares window-bar parts now. Returns whether
    /// that changed: the structure is rebuilt then, so its History leaves
    /// (or regains) the band above the app.
    pub(crate) fn note_parts_declared(&mut self) -> bool {
        let declared = crate::window_toolbar::declared().is_some();
        std::mem::replace(&mut self.parts_declared, declared) != declared
    }

    /// The widget tree changed: what it offers the search is looked at
    /// again when next asked.
    pub(crate) fn tree_changed(&mut self) {
        self.offer = None;
    }

    #[cfg(feature = "native")]
    /// The shell connection went away: a new one is told afresh.
    pub(crate) fn disconnected(&mut self) {
        self.sent = None;
    }
}

impl App {
    /// The window's bar presents search and History for this app (`false`:
    /// it stopped, or the app shows its own controls). Returns whether that
    /// changed; the app's structure is rebuilt then, so its header drops or
    /// regains the button that opens its search.
    pub(crate) fn set_window_presents_bar(&mut self, presents: bool) -> bool {
        if self.floating.window_bar.presents == presents {
            return false;
        }
        self.floating.window_bar.presents = presents;
        self.layout.request_rebuild();
        true
    }

    /// Tell the app's header row whether the window's bar presents search,
    /// before a structural rebuild builds it. A row keeps what it is told,
    /// so this only needs to reach rows built since.
    pub(crate) fn offer_window_bar_to_header(&mut self) {
        self.floating.window_bar.tree_changed();
        if self.floating.window_bar.presents {
            crate::widget::window_header::offer_window_search(self.root_widget.as_mut(), true);
        }
    }

    /// What the app's widgets offer the window's search, looked at once per
    /// widget tree.
    pub(crate) fn window_search_offer(&mut self) -> SearchOffer {
        self.window_search_offer_and_abilities().0
    }

    /// What the app's widgets offer the window's search and what their
    /// document's find offers beyond matching, looked at once per widget
    /// tree.
    fn window_search_offer_and_abilities(&mut self) -> (SearchOffer, FindAbilities) {
        if let Some(offer) = self.floating.window_bar.offer {
            return offer;
        }
        let root = self.root_widget.as_mut();
        let search = SearchOffer::of(root);
        let abilities = if search == SearchOffer::Document {
            FindAbilities::of_root(root)
        } else {
            FindAbilities::default()
        };
        self.floating.window_bar.offer = Some((search, abilities));
        (search, abilities)
    }

    /// Whether the app's Find (Ctrl+F), or its Find and Replace (Ctrl+H),
    /// opens the window bar's search instead of a find of the app's own: the
    /// bar shows this window from another process and the app has something
    /// to search in place (for replacing, a document).
    pub(crate) fn window_bar_takes(&mut self, opening: SearchOpening) -> bool {
        if !crate::window_toolbar::is_hosted() || !self.floating.window_bar.presents {
            return false;
        }
        self.offers_search(opening)
    }

    pub(super) fn offers_search(&mut self, opening: SearchOpening) -> bool {
        match opening {
            SearchOpening::Find => self.window_search_offer() != SearchOffer::Nothing,
            SearchOpening::Replace => self.window_search_offer() == SearchOffer::Document,
        }
    }

    #[cfg(any(feature = "native", test))]
    /// What the window offers the bar now.
    pub(crate) fn window_offer(&mut self) -> WindowOffer {
        let (search, find) = self.window_search_offer_and_abilities();
        WindowOffer {
            page: if self.withholds_captures() {
                None
            } else {
                crate::window_toolbar::offered_page()
                    .as_deref()
                    .and_then(tilo_net::page_to_continue)
            },
            search,
            count: self.floating.window_bar.driver.count().map(Into::into),
            history: self.window_history_control().map(Into::into),
            find,
            options: self.floating.window_bar.options,
            adopted: self.floating.window_bar.adopted.clone(),
        }
    }

    #[cfg(any(feature = "native", test))]
    /// The offer to send the shell, when it changed since it was last told.
    pub(crate) fn take_window_offer_change(&mut self) -> Option<WindowOffer> {
        // The document changed under an open search: its matches follow; a
        // query view's count follows its results.
        if matches!(
            self.floating.window_bar.driver.in_place(),
            InPlace::Document | InPlace::Query
        ) {
            self.drive_window_search(None, false);
        }
        let offer = self.window_offer();
        if self.floating.window_bar.sent.as_ref() == Some(&offer) {
            return None;
        }
        self.floating.window_bar.sent = Some(offer.clone());
        Some(offer)
    }

    #[cfg(any(feature = "native", test))]
    /// What the person did in the window's bar, after the input with the serial `after_input`
    /// (the shell's): run at once when the window handled that input and nothing waits, else it
    /// waits with what the window holds, where a ready bar action runs ahead of what waits for
    /// the app ([`super::held_input`]).
    pub(crate) fn receive_bar_event(&mut self, event: ToolbarEvent, after_input: Option<u32>) {
        // The bar is the window's own chrome: what the person does there waits only for the
        // input the shell sent before it, and for what they did in the bar before, never for
        // what waits on the app. The app's own part of it (its actions, its location field) is
        // a press on the app: it goes behind what the person typed before it, so Send sends the
        // words typed before it.
        let after = after_input.filter(|serial| !self.floating.window_bar.handled(*serial));
        // The press that made it is the person's press the window is handling now: kept with the
        // event, so an invocation it runs later names that press, never whatever came last.
        let press = tilo_ui_base::press::current();
        if after.is_some() || !self.input.held.is_empty() {
            self.input
                .held
                .hold(super::held_input::Held::Bar(after, press, event));
            // A ready bar action is the window's, so it runs now, ahead of what waits for the app;
            // the app's own part waits in its turn.
            self.give_held(None);
            return;
        }
        self.run_bar_event(&event, press);
    }

    /// The window handled the input with the serial `serial`, and everything before it: what
    /// the person did in the bar after it, and the controls the shell pressed after it, run
    /// now, before the window handles the input after.
    pub fn input_handled(&mut self, serial: u32) {
        let bar = &mut self.floating.window_bar;
        if bar.handled_input != Some(serial) {
            bar.handled_input = Some(serial);
        }
        self.give_held(None);
    }

    /// Run what the person did in the window's bar: the bar's search and History here, the
    /// app's own parts by the widgets that declared them, now, so that what it does comes
    /// before what the input after it does.
    #[cfg(any(feature = "native", test))]
    pub(super) fn run_bar_event(&mut self, event: &ToolbarEvent, press: Option<u32>) {
        // What the bar runs belongs to the press that made it: its invocation names that serial,
        // never the window's last input.
        let newest = press.map(|press| {
            let newest = tilo_ui_base::press::current();
            tilo_ui_base::press::note(press);
            newest
        });
        self.run_bar_event_naming(event);
        match newest {
            Some(Some(newest)) => tilo_ui_base::press::note(newest),
            Some(None) => tilo_ui_base::press::unhandled(),
            None => {}
        }
    }

    #[cfg(any(feature = "native", test))]
    fn run_bar_event_naming(&mut self, event: &ToolbarEvent) {
        if self.apply_window_bar_event(event).is_some() {
            return;
        }
        self.deliver_app_part_event(event.clone());
        // A host message asks for a new frame, but a frame syncs only when something asked
        // for it: without this, what the person typed or committed in the bar waited, unread,
        // for whatever made the app sync next (Enter in the address opened nothing).
        self.needs_sync = true;
        self.root_widget.settle(
            &mut tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
            &self.state.root,
        );
        // A part bound to an action runs it as a control invocation, as a frame's sync does.
        #[cfg(feature = "model")]
        let _ = self.dispatch_control_invocations();
    }

    /// Whether the window's own search is open: the bar's field has the person while it is.
    pub(crate) fn window_search_open(&self) -> bool {
        !matches!(self.floating.window_bar.driver.in_place(), InPlace::Nothing)
    }

    /// Hand the app an event about its own parts
    /// ([`crate::window_toolbar::take_events`]). A press on a part is a
    /// press on the app: it hands the app the keyboard
    /// ([`Self::hand_keyboard_to_app`]), as the display-less driver's
    /// `press_window_part` delivers one.
    pub(crate) fn deliver_app_part_event(&mut self, event: ToolbarEvent) {
        if crate::window_toolbar::deliver_to_app(event) {
            self.hand_keyboard_to_app();
        }
    }
}

#[cfg(any(feature = "native", test))]
impl App {
    /// Run what the bar's search or History control asked of this app.
    /// `None` for an event about the app's parts, which the app reads
    /// itself ([`crate::window_toolbar::take_events`]); else whether
    /// anything the app shows changed.
    pub(crate) fn apply_window_bar_event(&mut self, event: &ToolbarEvent) -> Option<bool> {
        Some(match event {
            ToolbarEvent::Search { query } => {
                self.open_window_search_driver();
                query.clone_into(&mut self.floating.window_bar.query);
                self.drive_window_search(None, false)
            }
            ToolbarEvent::SearchOptions { options } => {
                self.open_window_search_driver();
                self.floating.window_bar.options = *options;
                self.drive_window_search(None, false)
            }
            ToolbarEvent::SearchCover { cover } => {
                self.floating
                    .window_bar
                    .driver
                    .set_cover(cover.map(crate::window_toolbar::WholeRect::rect));
                self.drive_window_search(None, false)
            }
            ToolbarEvent::SearchReplace { with, all } => {
                let bar = &mut self.floating.window_bar;
                let touched = bar.driver.replace(
                    self.root_widget.as_mut(),
                    &bar.query,
                    bar.options,
                    with,
                    *all,
                );
                self.window_search_touched(touched);
                touched
            }
            ToolbarEvent::SearchStep { forward } => self.drive_window_search(Some(*forward), false),
            ToolbarEvent::SearchClose => {
                let touched = self.drive_window_search(None, true);
                self.floating.window_bar.query.clear();
                self.floating.window_bar.options = crate::widget::FindOptions::default();
                self.floating.window_bar.adopted = None;
                touched
            }
            ToolbarEvent::History => match self.window_history_control() {
                Some(control) => match self.invoke_window_history_control(control) {
                    Ok(()) => true,
                    Err(error) => {
                        tracing::debug!(%error, "window bar: History control refused");
                        false
                    }
                },
                None => false,
            },
            // The window floats as a card, or stands in its strip again: it draws on the card's
            // ground while it floats ([`tilo_ui_base::theme::Theme::as_card`]).
            ToolbarEvent::Floating { .. } => {
                crate::window_toolbar::deliver(event.clone());
                self.rebuild_theme();
                self.layout.layout_dirty = true;
                self.layout.request_rebuild();
                true
            }
            ToolbarEvent::ToggleSidebar
            | ToolbarEvent::Back
            | ToolbarEvent::Forward
            | ToolbarEvent::Commit { .. }
            | ToolbarEvent::Edit { .. }
            | ToolbarEvent::Action { .. } => return None,
        })
    }

    /// Carry the bar's search to the app's widgets. Returns whether anything
    /// the app shows changed.
    fn drive_window_search(&mut self, step: Option<bool>, finishing: bool) -> bool {
        let bar = &mut self.floating.window_bar;
        let touched = bar.driver.drive(
            self.root_widget.as_mut(),
            &bar.query,
            bar.options,
            step,
            finishing,
        );
        if let Some((query, options)) = bar.driver.take_adopted() {
            // The document went to a match on its own: the search runs its
            // query now, and the bar's field shows it.
            query.clone_into(&mut bar.query);
            bar.options = options;
            let serial = bar.adopted.as_ref().map_or(1, |shown| shown.serial + 1);
            bar.adopted = Some(crate::window_toolbar::AdoptedQuery {
                serial,
                query,
                options,
            });
        }
        self.window_search_touched(touched);
        touched
    }

    /// The bar's search opened on this app: what it acts on is what the
    /// app's widgets offer now.
    fn open_window_search_driver(&mut self) {
        if self.floating.window_bar.driver.in_place() == InPlace::Nothing {
            let offer = self.window_search_offer();
            self.floating.window_bar.driver.open(offer.into());
        }
    }

    /// What the search found shows on the app's next frame: matches
    /// painted, a match scrolled into view, a list narrowed, a match
    /// replaced (the widgets write it when they settle, in that frame's
    /// sync).
    fn window_search_touched(&mut self, touched: bool) {
        if touched {
            self.mark_semantic_tree_stale();
            self.layout.layout_dirty = true;
            // A replacement is written when the widgets settle, in the sync.
            self.needs_sync = true;
        }
    }
}

#[cfg(test)]
#[path = "window_bar_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "test_activation_tests.rs"]
mod test_activation_tests;
