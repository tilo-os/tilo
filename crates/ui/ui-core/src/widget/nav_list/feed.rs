//! A navigation list kept by an app that paints the rest of its window
//! itself ([`NavFeed`]).

use std::cell::RefCell;
use std::rc::Rc;

use vello::kurbo::{Point, Rect};

use super::{NavList, NavSection};

/// The app's side of a [`NavList`] that stands in a shell around it: the app shows its places
/// and the chosen one with [`Self::show`], and takes what the person chose with
/// [`Self::take_chosen`] and the section actions they ran ("New playlist") with
/// [`Self::take_section_actions`], the rows they checked with [`Self::take_checks`] and what
/// they folded with [`Self::take_expands`], the menus they asked for with [`Self::take_menus`]
/// and the names they gave with [`Self::take_renames`].
#[derive(Clone, Default)]
pub struct NavFeed(Rc<RefCell<Feed>>);

#[derive(Default)]
struct Feed {
    shown: Option<(Vec<NavSection>, Option<String>)>,
    /// Bumped whenever `shown` changes: each list reading the feed keeps
    /// the revision it last read.
    revision: u64,
    /// `revision` as a component's pass follows it: the app shows its places
    /// when it settles, after the pass whose list read the feed, so that pass
    /// syncs again to show them rather than resting on what it read.
    followed: Followed,
    chosen: Vec<String>,
    /// The person chose since the app last showed: the next show is the
    /// app's answer, read even where nothing changed, so a choice the app
    /// does not take (a call it joins, a row that is no place) is undone.
    answer_due: bool,
    section_actions: Vec<(String, String)>,
    checks: Vec<(String, bool)>,
    expands: Vec<(String, bool)>,
    item_actions: Vec<(String, String)>,
    menus: Vec<(String, Rect, Point)>,
    renames: Vec<(String, String)>,
    /// The row the app asked to rename, until the list opens its field.
    rename: Option<String>,
    /// What the app asked to open or fold, until the list does.
    openings: Vec<(String, bool)>,
    /// The list's own layout node: where the keyboard goes to rename.
    node: Option<crate::taffy::NodeId>,
    rows: Vec<(String, Rect)>,
    rect: Option<Rect>,
}

/// What a pass that read the feed follows ([`Feed::followed`]).
#[derive(Clone)]
struct Followed(tilo_ui_base::component_inputs::Shared);

impl Default for Followed {
    fn default() -> Self {
        Self(tilo_ui_base::component_inputs::Shared::new(0))
    }
}

impl NavFeed {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Show these places, with `selected` chosen. Cheap when nothing
    /// changed.
    pub fn show(&self, sections: Vec<NavSection>, selected: Option<String>) {
        let next = Some((sections, selected));
        let mut feed = self.0.borrow_mut();
        let answer = std::mem::take(&mut feed.answer_due);
        if feed.shown != next || answer {
            feed.shown = next;
            feed.revision = feed.revision.wrapping_add(1);
            feed.followed.0.moved();
        }
    }

    #[must_use]
    pub fn shown(&self) -> Option<(Vec<NavSection>, Option<String>)> {
        self.0.borrow().shown.clone()
    }

    #[must_use]
    pub fn take_chosen(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut().chosen)
    }

    #[must_use]
    pub fn take_section_actions(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.borrow_mut().section_actions)
    }

    /// The rows the person checked or cleared since the last call, as
    /// (place id, now checked), oldest first.
    #[must_use]
    pub fn take_checks(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.0.borrow_mut().checks)
    }

    /// The sections and rows the person opened or folded since the last
    /// call, as (id, now open), oldest first: what the app keeps folded.
    #[must_use]
    pub fn take_expands(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.0.borrow_mut().expands)
    }

    /// The item actions the person ran since the last call, as (place id,
    /// action id), oldest first ([`NavList::fed_actions`]).
    #[must_use]
    pub fn take_item_actions(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.borrow_mut().item_actions)
    }

    /// The menus the person asked for since the last call, as (place or section id, the row's
    /// lift, where the menu opens), oldest first ([`NavList::fed_menus`]).
    #[must_use]
    pub fn take_menus(&self) -> Vec<(String, Rect, Point)> {
        std::mem::take(&mut self.0.borrow_mut().menus)
    }

    /// The names the person gave rows or sections in place since the last
    /// call, as (id, name), oldest first ([`NavList::fed_renames`]).
    #[must_use]
    pub fn take_renames(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.0.borrow_mut().renames)
    }

    /// Open the rename field on the row or section `id` (its menu's Rename), handing the list
    /// the keyboard through `focus_target`, the one of the event that asked for it
    /// ([`tilo_ui_base::widget::EventCtx`]).
    pub fn begin_rename(&self, id: &str, focus_target: &mut Option<crate::taffy::NodeId>) {
        let mut feed = self.0.borrow_mut();
        feed.rename = Some(id.to_owned());
        if let Some(node) = feed.node {
            *focus_target = Some(node);
        }
    }

    /// Open or fold the section or row `id` as the person would (its
    /// menu's Collapse): the list keeps what the person folds, so the app
    /// asks it rather than showing it folded.
    pub fn set_open(&self, id: &str, open: bool) {
        self.0.borrow_mut().openings.push((id.to_owned(), open));
    }

    /// Where the list stood when it last painted (window coordinates): with
    /// the app's own area, where a menu over the list may open.
    #[must_use]
    pub fn list_rect(&self) -> Option<Rect> {
        self.0.borrow().rect
    }

    /// The place whose row is at `point` (window coordinates) and its row,
    /// as the list last painted them: where a drag the app runs from its
    /// own content would be let go ("onto this playlist").
    #[must_use]
    pub fn place_at(&self, point: Point) -> Option<(String, Rect)> {
        self.0
            .borrow()
            .rows
            .iter()
            .find(|(_, rect)| rect.contains(point))
            .cloned()
    }

    pub(super) fn publish_rows(&self, rect: Rect, rows: Vec<(String, Rect)>) {
        let mut feed = self.0.borrow_mut();
        feed.rect = Some(rect);
        feed.rows = rows;
    }

    pub(super) fn publish_node(&self, node: crate::taffy::NodeId) {
        self.0.borrow_mut().node = Some(node);
    }

    pub(super) fn take_rename_request(&self) -> Option<String> {
        self.0.borrow_mut().rename.take()
    }

    pub(super) fn take_openings(&self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.0.borrow_mut().openings)
    }

    /// What a list that last read revision `seen` has not read yet.
    fn pull(&self, seen: &mut Option<u64>) -> Option<(Vec<NavSection>, Option<String>)> {
        let feed = self.0.borrow();
        feed.followed.0.read();
        if *seen == Some(feed.revision) {
            return None;
        }
        *seen = Some(feed.revision);
        feed.shown.clone()
    }
}

impl NavList {
    /// Show what `feed` shows, and hand it the person's choices.
    #[must_use]
    pub fn fed_by(self, feed: &NavFeed) -> Self {
        let (reads, chooses, acts) = (feed.clone(), feed.clone(), feed.clone());
        let (checks, folds) = (feed.clone(), feed.clone());
        let id = tilo_ui_base::widget::Widget::test_id(&*self.list)
            .unwrap_or("navigation")
            .to_owned();
        let mut list = self
            .follow({
                let mut seen = None;
                move || reads.pull(&mut seen)
            })
            .on_choose(id, move |id| {
                let mut feed = chooses.0.borrow_mut();
                feed.chosen.push(id);
                feed.answer_due = true;
            })
            .on_section_action(move |section, action| {
                acts.0
                    .borrow_mut()
                    .section_actions
                    .push((section.to_owned(), action.to_owned()));
            })
            .on_check(move |id, checked| {
                checks.0.borrow_mut().checks.push((id.to_owned(), checked));
            })
            .on_expand(move |id, open| folds.0.borrow_mut().expands.push((id.to_owned(), open)));
        list.feed = Some(feed.clone());
        list
    }

    /// Hand the menus the person asks for to `feed`
    /// ([`NavFeed::take_menus`]).
    #[must_use]
    pub fn fed_menus(self, feed: &NavFeed) -> Self {
        let asks = feed.clone();
        self.on_context_menu(move |id, lift, at| {
            asks.0.borrow_mut().menus.push((id.to_owned(), lift, at));
        })
    }

    /// Hand the names the person gives in place to `feed`
    /// ([`NavFeed::take_renames`]).
    #[must_use]
    pub fn fed_renames(self, feed: &NavFeed) -> Self {
        let names = feed.clone();
        self.on_rename(move |id, name| {
            names.0.borrow_mut().renames.push((id.to_owned(), name));
        })
    }

    /// Offer `actions` at the trailing edge of the rows that do not opt out
    /// ([`super::NavItem::without_actions`]), and hand what the person runs
    /// to `feed` ([`NavFeed::take_item_actions`]).
    #[must_use]
    pub fn fed_actions(self, feed: &NavFeed, actions: Vec<super::NavAction>) -> Self {
        let runs = feed.clone();
        self.item_actions(actions, move |place, action| {
            runs.0
                .borrow_mut()
                .item_actions
                .push((place.to_owned(), action.to_owned()));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The places a conversation list shows, with `unread` waiting in one
    /// conversation.
    fn conversations(unread: u32) -> Vec<NavSection> {
        vec![NavSection::new(
            "direct",
            "Direct messages",
            vec![super::super::NavItem::new("scout", "Scout").live_count(unread)],
        )]
    }

    /// Chat counts what reached a conversation as it reads its messages, and
    /// shows the count in the shell's sidebar when it settles: after the pass
    /// whose list read the feed. That pass does not stand on what it read: its
    /// window syncs again, and the sidebar shows the count.
    #[test]
    fn a_pass_whose_list_read_the_feed_syncs_again_once_the_app_shows_a_new_count() {
        let scope = tilo_process_services::wake::WakeScope::new();
        let window = scope.handle();
        let feed = NavFeed::new();
        feed.show(conversations(2), None);
        let mut seen = None;
        let ((), reads) = tilo_ui_base::component_inputs::reading(&window, || {
            assert!(feed.pull(&mut seen).is_some(), "the list reads the places");
        });
        feed.show(conversations(2), None);
        assert_eq!(
            reads.stand(),
            Ok(()),
            "showing the same places moves nothing"
        );
        feed.show(conversations(3), None);
        assert_eq!(
            reads.stand(),
            Err("ui.component.loud.reads"),
            "the window syncs again for the count it does not show yet"
        );
    }
}
