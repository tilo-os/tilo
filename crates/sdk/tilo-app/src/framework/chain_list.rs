//! Reading back through a chain's parts ([`Chain`]): the list view of
//! anything an app keeps as a chain, a chat's messages or a log.
//!
//! A device holds a chain's head, and whatever earlier parts someone read
//! back to. A view of the chain opens the part before the oldest it holds
//! when its reader comes to the top of what it shows, one part at a time:
//! the next only once the last one opened is here. A part this device has
//! none of is asked of the workspace ([`Chain::hold`]); until it is here, the
//! view reserves the place its items will take and shows them arriving
//! ([`ChainPager::asked`]). When the workspace's hosts sent everything they hold
//! without it, or none is connected, the place says the earlier items are
//! not available, with nothing spinning ([`ChainPager::unavailable`]), until
//! it arrives after all. The view keeps the item the reader looks at where
//! it is while earlier ones come in above it.
//!
//! One more reason to read back is the app's to give: **an item looked
//! for** that no part held here has (a link to an old message):
//! [`ChainPager::seek`] opens earlier parts in turn until one has it, or the
//! chain's first part did not. What a view counts across parts it does not
//! hold (a reader's unread messages) a part carries of the ones before it
//! ([`super::Chained::carry`]), so nothing is held for it.
//!
//! [`ChainPager`] is the mechanism, for a view that paints its own rows;
//! [`ChainList`] is the same as a [`ListModel`] for a [`VirtualList`].
//! Nothing here polls: the chain's [`Chain::revision`] moves, and the
//! store wakes the window ([`ui_app::resource::ResourceStore::wake_on_arrival`]),
//! when a part's history arrives or the workspace says it has none of it, and
//! opening a part waits for a pass where the app's records take writes
//! ([`ChainPager::settle`]).
//!
//! [`VirtualList`]: ui_app::widget::virtual_list::VirtualList

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

use tilo_resource::Resource;
use tilo_ui_base::collection_transition::ListModelChange;
use tilo_ui_base::{arriving::Arrival, arriving::ArrivalClock, arriving::Source};
use ui_app::widget::virtual_list::ListModel;

use super::chain::{Chain, Chained, PartArrival};

/// What a settle pass of a [`ChainPager`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paged {
    /// Nothing to open, or not now.
    Nothing,
    /// Opened part `n`: held from this device, or on its way from the workspace.
    Opened(u64),
    /// A held part has the item [`ChainPager::seek`] looked for.
    Found,
    /// Every part is held and none has the item looked for.
    NotFound,
}

/// A predicate over one part: whether it holds what is looked for.
type Seek<P> = Box<dyn Fn(&<P as Resource>::State) -> bool>;

/// Where a view stands reading back through a chain. See the
/// module docs (`self`).
pub struct ChainPager<P: Chained> {
    chain: Chain<P>,
    /// The reader came to the top of what is held.
    wanted: bool,
    seeking: Option<Seek<P>>,
    /// When the part on its way was asked for, from the workspace.
    asked: Option<ArrivalClock>,
}

impl<P: Chained> ChainPager<P> {
    #[must_use]
    pub fn new(chain: Chain<P>) -> Self {
        Self {
            chain,
            wanted: false,
            seeking: None,
            asked: None,
        }
    }

    #[must_use]
    pub fn chain(&self) -> &Chain<P> {
        &self.chain
    }

    /// The oldest part held or asked for; `None` while nothing was written
    /// to the chain.
    #[must_use]
    pub fn oldest(&self) -> Option<u64> {
        let held = self.chain.parts().first().map(|(index, _)| *index);
        let asked = self.chain.waited().first().map(|(index, _)| *index);
        held.into_iter().chain(asked).min()
    }

    /// Whether the chain has parts before the oldest held or asked for.
    #[must_use]
    pub fn has_earlier(&self) -> bool {
        self.oldest().is_some_and(|oldest| oldest > 0)
    }

    /// Whether a part asked for is still on its way from the workspace.
    #[must_use]
    pub fn arriving(&self) -> bool {
        self.waiting(PartArrival::Arriving)
    }

    /// Whether a part asked for is not available from the workspace's hosts: it
    /// is not coming until that changes, and nothing before it is asked
    /// for.
    #[must_use]
    pub fn unavailable(&self) -> bool {
        self.waiting(PartArrival::Unavailable)
    }

    /// Whether an earlier part asked for stands at `arrival`: one before
    /// the newest part, which, still arriving itself, holds back reading
    /// back without being earlier.
    fn waiting(&self, arrival: PartArrival) -> bool {
        let waited = self.chain.waited();
        let held = self.chain.parts().last().map(|(index, _)| *index);
        let newest = held
            .into_iter()
            .chain(waited.last().map(|(index, _)| *index))
            .max();
        waited
            .iter()
            .any(|(index, waiting)| *waiting == arrival && Some(*index) != newest)
    }

    /// Whether the view shows a place for earlier items above what it
    /// holds: there are earlier parts, or one asked for is not here.
    #[must_use]
    pub fn loading(&self) -> bool {
        self.has_earlier() || !self.chain.waited().is_empty()
    }

    /// Whether reading back waits on the workspace: a part is on its way, or
    /// the workspace has none of one.
    fn held_up(&self) -> bool {
        !self.chain.waited().is_empty()
    }

    /// When the part on its way was asked for, and from where: what a
    /// view's placeholder for it steps through
    /// ([`ui_app::widget::ArrivalFace`]). `None` while nothing is on its
    /// way.
    #[must_use]
    pub fn asked(&self) -> Option<&ArrivalClock> {
        self.asked.as_ref().filter(|_| self.arriving())
    }

    /// The reader came to the top of what is held: the next settle pass
    /// opens the part before.
    pub fn reached_top(&mut self) {
        if self.has_earlier() && !self.held_up() {
            self.wanted = true;
        }
    }

    /// Look for the item `found` names in the parts held, and open earlier
    /// ones in turn until one has it: a settle pass answers [`Paged::Found`]
    /// or [`Paged::NotFound`].
    pub fn seek(&mut self, found: impl Fn(&P::State) -> bool + 'static) {
        self.seeking = Some(Box::new(found));
    }

    /// Whether an item is looked for.
    #[must_use]
    pub fn seeking(&self) -> bool {
        self.seeking.is_some()
    }

    /// Whether a settle pass has something to do now: a view asks for one
    /// (a frame) when this turns true.
    #[must_use]
    pub fn wants_settle(&self) -> bool {
        if self.seeking.is_some() {
            return !self.arriving();
        }
        self.has_earlier() && !self.held_up() && self.wanted
    }

    /// Open the part before the oldest held when the reader reached the top
    /// or an item is looked for; one at a time, once the last one opened
    /// arrived. Run where the app's records take writes (a settle pass);
    /// anywhere else it waits.
    pub fn settle(&mut self) -> Paged {
        if !self.chain.takes_changes() {
            return Paged::Nothing;
        }
        let parts = self.chain.parts();
        if let Some(found) = &self.seeking
            && parts.iter().any(|(_, part)| found(part))
        {
            self.seeking = None;
            return Paged::Found;
        }
        if self.arriving() {
            return Paged::Nothing;
        }
        let Some(oldest) = self.oldest() else {
            return Paged::Nothing;
        };
        // Nothing before a part the workspace has none of is asked for.
        if oldest == 0 || self.unavailable() {
            self.wanted = false;
            if self.seeking.take().is_some() {
                return Paged::NotFound;
            }
            return Paged::Nothing;
        }
        if !(self.wanted || self.seeking.is_some()) {
            return Paged::Nothing;
        }
        self.wanted = false;
        let earlier = oldest.saturating_sub(1);
        match self.chain.hold(earlier) {
            Ok(()) => {
                if self.chain.waiting(earlier).is_some() {
                    self.asked = Some(ArrivalClock::new(
                        tilo_process_services::time::now(),
                        Source::Remote,
                    ));
                }
                Paged::Opened(earlier)
            }
            Err(error) => {
                tracing::warn!(kind = P::KIND, part = earlier, %error, "earlier part not opened");
                self.seeking = None;
                Paged::Nothing
            }
        }
    }
}

/// A row of a [`ChainList`]: the place of the items still to come from
/// earlier parts, or an item.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChainRow<K> {
    Earlier,
    Item(K),
}

/// The items of the parts held, oldest first, each with its key.
type Rows<P, K, T> = Box<dyn Fn(&[(u64, Rc<<P as Resource>::State>)]) -> Vec<(K, T)>>;

/// A chain's items as a [`ListModel`]: every held part's items, oldest
/// first, after a row for the earlier parts while there are any
/// ([`ChainRow::Earlier`], pending while one is on its way, failed with
/// why when the workspace's hosts have none of it). Showing that
/// row opens the part before ([`ChainPager::reached_top`]); a
/// [`VirtualList`](ui_app::widget::virtual_list::VirtualList) keeps the
/// row the reader looks at in place as items come in above it.
pub struct ChainList<P: Chained, K, T> {
    pager: ChainPager<P>,
    rows: Rows<P, K, T>,
    items: Vec<(K, T)>,
    index: HashMap<K, usize>,
    earlier: bool,
    /// Why the earlier parts' row shows no more, while the workspace's hosts
    /// have none of the part before.
    unavailable: Option<String>,
    seen: Option<u64>,
}

impl<P: Chained, K: Clone + Eq + Hash + 'static, T> ChainList<P, K, T> {
    /// The items `rows` reads from the parts `chain` holds.
    #[must_use]
    pub fn new(
        chain: Chain<P>,
        rows: impl Fn(&[(u64, Rc<P::State>)]) -> Vec<(K, T)> + 'static,
    ) -> Self {
        let mut list = Self {
            pager: ChainPager::new(chain),
            rows: Box::new(rows),
            items: Vec::new(),
            index: HashMap::new(),
            earlier: false,
            unavailable: None,
            seen: None,
        };
        list.read();
        list
    }

    #[must_use]
    pub fn pager(&mut self) -> &mut ChainPager<P> {
        &mut self.pager
    }

    /// The item of row `index`; `None` for the earlier parts' row.
    #[must_use]
    pub fn item(&self, index: usize) -> Option<&T> {
        let index = index.checked_sub(usize::from(self.earlier))?;
        self.items.get(index).map(|(_, item)| item)
    }

    /// Read the items again when the chain moved. Whether it did.
    fn read(&mut self) -> bool {
        let revision = self.pager.chain().revision();
        if self.seen == Some(revision) {
            return false;
        }
        self.seen = Some(revision);
        self.items = (self.rows)(&self.pager.chain().parts());
        self.index = self
            .items
            .iter()
            .enumerate()
            .map(|(at, (key, _))| (key.clone(), at))
            .collect();
        self.earlier = self.pager.loading();
        self.unavailable = self
            .pager
            .unavailable()
            .then(tilo_ui_conversation::EarlierUnavailableFace::label);
        true
    }
}

impl<P: Chained, K: Clone + Eq + Hash + 'static, T> ListModel for ChainList<P, K, T> {
    type Key = ChainRow<K>;

    fn len(&self) -> usize {
        self.items.len().saturating_add(usize::from(self.earlier))
    }

    fn key_at(&self, index: usize) -> Option<Self::Key> {
        if self.earlier && index == 0 {
            return Some(ChainRow::Earlier);
        }
        let index = index.checked_sub(usize::from(self.earlier))?;
        self.items
            .get(index)
            .map(|(key, _)| ChainRow::Item(key.clone()))
    }

    fn index_of(&self, key: &Self::Key) -> Option<usize> {
        match key {
            ChainRow::Earlier => self.earlier.then_some(0),
            ChainRow::Item(key) => self
                .index
                .get(key)
                .map(|at| at.saturating_add(usize::from(self.earlier))),
        }
    }

    fn row_state(&self, index: usize) -> Arrival<(), &str> {
        if self.earlier && index == 0 {
            if let Some(why) = &self.unavailable {
                return Arrival::Failed(why);
            }
            return Arrival::Pending {
                from: Source::Remote,
            };
        }
        Arrival::Ready(())
    }

    fn request_range(&mut self, range: Range<usize>, _open: Option<&Self::Key>) {
        if self.earlier && range.start == 0 {
            self.pager.reached_top();
            // Here when the app's records take writes; otherwise at the
            // next pass that reads the list.
            self.pager.settle();
        }
    }

    fn poll_changed(&mut self) -> bool {
        if self.pager.wants_settle() {
            self.pager.settle();
        }
        self.read()
    }

    fn poll_changes(&mut self) -> Vec<ListModelChange<Self::Key>> {
        Vec::new()
    }
}
