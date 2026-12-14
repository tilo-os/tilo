//! A shared window's page on the device that shows it, and what the tile of a shared window holds.
//!
//! A window whose app draws its page travels as that page ([`crate::page_track`]): its host
//! announces a stream whose codec is the display list, and the page's objects come over the
//! workspace's live session on a track of their own. The live session opens what it carried and hands each
//! object over whole, its header on it; the tile takes the payload, as the publisher's engine
//! encoded it.
//!
//! A stream's start says nothing of what is on the screen. The tile it makes shows an arriving
//! card until a picture is decoded or a page's whole frame came, so whether a window is pictured
//! is asked of its tile, every pass, and never read off the start. A picture is decoded off the
//! loop and the shell takes it into the tile while it builds a frame, which is after that turn's
//! pass of the shares, so the tiles are asked once more when the frame is drawn
//! ([`WindowShares::follow_drawn`]): a turn never ends with the reading and the tile apart.

use super::peer::PeerViews as _;
use std::time::{Duration, Instant};

use super::peer::StreamState;
use iroh::EndpointId;
use tilo_desktop_model::TabId;
use tilo_live::live::Track;
use tilo_live::page::PageObject;
use tilo_live::share::{Control, Said};
use tilo_session_core::desktop::state::DesktopHandle;

use super::{PeerStreamStart, Received, WhyEnded, WindowShares, hosted_window, tab_title};

/// How long a page this device asked the live session for may take to arrive before the reading says the
/// device that runs its window sent none: what that device gives its app to hand the page over
/// ([`crate::page_track::HAND_OVER_BOUND`]), and five seconds for the ask and the page to cross
/// the live session, so this side never says it before the other one can.
pub(super) const ARRIVAL_BOUND: Duration =
    crate::page_track::HAND_OVER_BOUND.saturating_add(Duration::from_secs(5));

/// How this device stands with a window's page it asks the live session for and holds nothing of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Awaited {
    /// It asks for none, or its tile holds the page.
    #[default]
    Nothing,
    /// It asks since then, and the page has [`ARRIVAL_BOUND`] from then to come.
    Since(Instant),
    /// The page did not come in that time: the device that runs the window was asked and sent
    /// none.
    Overdue,
}

impl WindowShares {
    /// An authenticated announcement describes a page. It can turn an unrecognized app's
    /// picture share into an offer, but never into a watch. A delayed announcement after a
    /// stop or leave cannot install a new tile.
    pub(super) fn page_announced(
        &mut self,
        shell: &DesktopHandle,
        sync: &crate::sync::Client,
        from: EndpointId,
        workspace: &str,
        control: &Control,
    ) {
        let Control::Page { tab, app_id, .. } = control else {
            return;
        };
        let Some(offer) = self.share.get_mut(tab) else {
            return;
        };
        if offer.host != from || offer.workspace != workspace || offer.app_id != *app_id {
            return;
        }
        let place = offer.shown_in;
        if !shell.read(|tree| {
            hosted_window(tree, place)
                .is_some_and(|(host, app)| super::device_key(&host) == Some(from) && app == *app_id)
        }) {
            return;
        }
        if !offer.as_page {
            offer.as_page = true;
            self.changed();
        }
        let Some(watch) = self.watching.get_mut(&(workspace.to_owned(), *tab)) else {
            return;
        };
        if watch.host != from || !watch.explicit {
            self.unwatch(shell, *tab, workspace);
            return;
        }
        watch.last_page = Some(Instant::now());
        let peer = neighbour_wire::peer_handle(from.as_bytes());
        if let Some(held) = self.received.get(&(peer, *tab)) {
            if held.page && held.host == from && held.workspace == workspace {
                // A renewal repeats the announcement. Keep a decoded frame, but if a
                // static page's first keyframe was lost, no later delta can reveal that.
                if !held.pictured {
                    sync.say(
                        workspace,
                        &[Said {
                            to: *from.as_bytes(),
                            control: Control::Keyframe { tab: *tab, seq: 0 },
                        }],
                    );
                }
                return;
            }
            self.end_tab(shell, *tab, WhyEnded::Restarted);
        }
        let (title, sharer) = shell.read(|tree| tab_title(tree, place));
        let Some(mut start) = PeerStreamStart::announced(control, peer, sharer, title, false)
        else {
            return;
        };
        start.tab = place;
        self.received.insert(
            (peer, *tab),
            Received {
                tab: *tab,
                host: from,
                workspace: workspace.to_owned(),
                shown: false,
                start,
                page: true,
                pictured: false,
                awaited: Awaited::Nothing,
            },
        );
        self.changed();
    }

    /// A static page need not send frames. Its host still acknowledges each view renewal.
    /// Stop showing the old frame if the connection breaks or the host falls silent. The
    /// current watch can get a fresh frame when the same grant and connection return.
    pub(super) fn drop_stale_pages(&mut self, shell: &DesktopHandle, now: Instant) {
        let expired: Vec<TabId> = self
            .received
            .values()
            .filter(|stream| stream.page)
            .filter(|stream| {
                let connected = matches!(
                    self.live.get(&stream.workspace),
                    Some(crate::live::LiveState::Open { lent: false, .. })
                );
                let watch = self.watching.get(&(stream.workspace.clone(), stream.tab));
                !connected
                    || !watch.is_some_and(|watch| {
                        watch.host == stream.host
                            && watch.explicit
                            && watch.last_page.is_some_and(|at| {
                                now.saturating_duration_since(at) < self.view.expiry
                            })
                    })
            })
            .map(|stream| stream.tab)
            .collect();
        for tab in expired {
            self.end_tab(shell, tab, WhyEnded::Restarted);
            self.changed();
        }
    }

    /// One object of the page of the window `tab` the device `from` shares, as the live session opened
    /// it: its payload goes to the tile that draws that window.
    pub(super) fn page_heard(
        &mut self,
        shell: &DesktopHandle,
        workspace: &str,
        from: EndpointId,
        tab: TabId,
        body: &[u8],
    ) {
        let Some(stream) = self
            .received
            .get(&(neighbour_wire::peer_handle(from.as_bytes()), tab))
            .filter(|stream| stream.page && stream.host == from && stream.workspace == workspace)
        else {
            return;
        };
        if body.is_empty() {
            // The live session ended its reader. Drop even a previously pictured frame
            // immediately. Only a new announcement for a still-authorized watch can resume.
            self.end_tab(shell, tab, WhyEnded::Restarted);
            self.changed();
            return;
        }
        let Ok(object) = tilo_failure::ignored!(
            "the live session opened only what its relay validated as a page object",
            PageObject::decode(body)
        ) else {
            return;
        };
        shell.peer_surface_page(
            neighbour_wire::peer_handle(from.as_bytes()),
            stream.start.surface,
            &object,
        );
    }

    /// Ask the tile of each window this device shows whether it holds the window now, so the
    /// reading says a window is pictured only while its tile draws it.
    pub(super) fn follow_pictured(&mut self, shell: &DesktopHandle) {
        let mut changed = false;
        for ((peer, surface), stream) in &mut self.received {
            let pictured = stream.shown
                && shell
                    .peer_stream_read(*peer, *surface)
                    .is_some_and(|tile| tile.state == StreamState::Pictured);
            changed |= pictured != stream.pictured;
            stream.pictured = pictured;
        }
        if changed {
            self.changed();
        }
    }

    /// Ask the tiles again once the shell drew its frame. A tile's decoder never holds the loop:
    /// the picture of a unit comes out later, and the shell takes it into the tile while it builds
    /// the frame, after the pass of the shares that turn. Asked only in that pass, the reading
    /// went on saying the window waits for its first picture, under a tile that showed it, until
    /// something else brought the next pass. A device that shows no shared window asks nothing.
    pub(crate) fn follow_drawn(&mut self, shell: &DesktopHandle) {
        if !self.received.is_empty() {
            self.follow_pictured(shell);
        }
    }

    /// Note which pages this device asks the live session for and holds nothing of for longer than a
    /// page takes to come ([`ARRIVAL_BOUND`]), so the reading says which side such a window waits
    /// on: this device asked, and the one that runs the window sent no page.
    pub(super) fn follow_overdue(&mut self, now: Instant) {
        let mut changed = false;
        let mut due: Option<Instant> = None;
        for stream in self.received.values_mut() {
            let asks = stream.page
                && !stream.pictured
                && self
                    .shown_tracks
                    .get(&stream.workspace)
                    .is_some_and(|hosts| {
                        hosts
                            .get(&stream.host)
                            .is_some_and(|tracks| tracks.contains(&Track::Page(stream.tab)))
                    });
            let awaited = match stream.awaited {
                _ if !asks => Awaited::Nothing,
                Awaited::Nothing => Awaited::Since(now),
                Awaited::Since(since) if now.saturating_duration_since(since) >= ARRIVAL_BOUND => {
                    Awaited::Overdue
                }
                kept => kept,
            };
            changed |= (awaited == Awaited::Overdue) != (stream.awaited == Awaited::Overdue);
            stream.awaited = awaited;
            if let Awaited::Since(since) = awaited {
                due = match (due, since.checked_add(ARRIVAL_BOUND)) {
                    (Some(first), Some(this)) => Some(first.min(this)),
                    (first, this) => first.or(this),
                };
            }
        }
        self.arrival_due = due;
        if changed {
            self.changed();
        }
    }
}
