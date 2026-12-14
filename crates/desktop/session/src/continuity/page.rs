//! A page offer names a window, never its URL. On a press the other device looks
//! at that same, still ordinary window again. Its reply goes straight back on the
//! authenticated link. Nothing received without an outstanding press opens a page.

use std::time::{Duration, Instant};

use tilo_network_actor::fabric::PageAddress;

use super::{
    ContinuityOffer, DeviceId, PersonalFabricAction, PersonalFabricActionEnvelope, now_ms,
    offer_id, t,
};

/// A reply that comes later no longer has the press that asked for it.
const WAIT: Duration = Duration::from_secs(10);

pub(super) struct Pending {
    request: [u8; 16],
    offer: ContinuityOffer,
    started: Instant,
}

impl Pending {
    pub(super) fn remaining(&self) -> Duration {
        WAIT.saturating_sub(self.started.elapsed())
    }
}

impl super::Across {
    /// Consume the press once, and only for the response from the device it named.
    fn take_page_reply(&mut self, peer: &DeviceId, request: &[u8; 16]) -> Option<Pending> {
        self.pending
            .take_if(|pending| pending.offer.from == peer.as_str() && pending.request == *request)
    }
}

impl crate::Shared {
    /// No page command can be sent just by displaying a window or a chip. This is
    /// reached only through the person's Take action on a current, certified offer.
    pub(super) fn request_page(&self, offer: ContinuityOffer) {
        let Some(attached) = self.continuity.borrow().attached().cloned() else {
            return;
        };
        if !self.page_still_offered(&offer) {
            return;
        }
        if !self.page_destination(&offer) {
            self.page_unavailable(&offer, &self.not_opened(&offer.app_id));
            return;
        }
        let sent = attached.page_link().and_then(|fabric| {
            let target = DeviceId::new(offer.from.clone()).ok()?;
            let request = PersonalFabricAction::RequestPage {
                workspace: offer.workspace.clone(),
                tab: offer.tab.parse().ok()?,
                shown_ms: offer.shown_ms,
            };
            fabric
                .try_send_personal_fabric_action(&target, request)
                .ok()
        });
        if let Some(request) = sent {
            self.continuity.borrow_mut().pending = Some(Pending {
                request,
                offer,
                started: Instant::now(),
            });
        } else {
            self.page_unavailable(&offer, &t("session-continuity-page-unreachable"));
        }
    }

    pub(super) fn expire_page_request(&self) {
        let expired = self
            .continuity
            .borrow_mut()
            .pending
            .take_if(|pending| pending.remaining().is_zero());
        if let Some(pending) = expired {
            self.page_unavailable(&pending.offer, &t("session-continuity-page-unreachable"));
        }
    }

    /// Only page frames reach here. Check both current certificates even on an already
    /// authenticated connection, which can outlive a revocation or a settings change.
    pub(crate) fn receive_page(
        &self,
        peer: &DeviceId,
        envelope: &PersonalFabricActionEnvelope,
        locked: bool,
    ) {
        let Some(attached) = self.continuity.borrow().attached().cloned() else {
            return;
        };
        let Some(fabric) = attached.page_link() else {
            return;
        };
        let Ok(local) = DeviceId::new(hex::encode(attached.local)) else {
            return;
        };
        if envelope
            .validate_at(peer, &local, tilo_clock::unix_now_ms())
            .is_err()
        {
            return;
        }
        let record = attached.devices.get();
        let certified = attached.certified_devices(&record);
        if !certified.contains_key(peer.as_str()) || !certified.contains_key(local.as_str()) {
            return;
        }
        match &envelope.action {
            PersonalFabricAction::RequestPage {
                workspace,
                tab,
                shown_ms,
            } => {
                let kept = record
                    .continuity
                    .get(&tilo_resource::Id::from_raw(local.as_str().to_owned()));
                let address = kept
                    .filter(|offer| {
                        !locked
                            && offer.from == local.as_str()
                            && offer.shown_ms == *shown_ms
                            && offer.shown_at(now_ms())
                            && offer.tab == tab.to_string()
                            && offer.workspace == *workspace
                            && offer.to.is_empty()
                            && offer.answer_of(peer.as_str()).is_none()
                    })
                    .and_then(|offer| self.current_page(offer))
                    .map(PageAddress);
                let reply = PersonalFabricAction::PageAnswer {
                    request_id: envelope.request_id,
                    address,
                };
                if fabric.try_send_personal_fabric_action(peer, reply).is_err() {
                    tracing::debug!("the requesting device could not be reached for this page");
                }
            }
            PersonalFabricAction::PageAnswer {
                request_id,
                address,
            } => {
                let pending = self
                    .continuity
                    .borrow_mut()
                    .take_page_reply(peer, request_id);
                let Some(pending) = pending else {
                    return;
                };
                let offer = &pending.offer;
                if locked || pending.remaining().is_zero() || !self.page_still_offered(offer) {
                    self.page_unavailable(offer, &t("session-continuity-page-unavailable"));
                    return;
                }
                let Some(address) = address else {
                    self.page_unavailable(offer, &t("session-continuity-page-unavailable"));
                    return;
                };
                match self.open_page(offer, &address.0) {
                    Ok(()) => {
                        self.continuity
                            .borrow()
                            .answer(&offer.from, offer.shown_ms, true, None);
                    }
                    Err(reason) => self.page_unavailable(offer, &reason),
                }
            }
            _ => {}
        }
    }

    /// The source side. A different address in the same tab needs a fresh offer.
    fn current_page(&self, offer: &ContinuityOffer) -> Option<String> {
        let front = self.continuable_front()?;
        let across = self.continuity.borrow();
        let sent = across.offered.as_ref()?;
        if sent.shown_ms != offer.shown_ms
            || sent.tab != offer.tab
            || sent.workspace != offer.workspace
            || sent.app_id != offer.app_id
            || across.looked.as_ref() != Some(&front)
            || !self.window_shares.borrow_mut().declares_page(&front.app)
        {
            return None;
        }
        tilo_net::page_to_continue(front.page.as_deref()?)
    }

    fn page_still_offered(&self, offer: &ContinuityOffer) -> bool {
        let id = offer_id(&offer.from, offer.shown_ms);
        self.continuity
            .borrow()
            .offered_as(&id, now_ms())
            .is_some_and(|(_, kept)| {
                kept.app_id == offer.app_id
                    && kept.workspace == offer.workspace
                    && kept.tab == offer.tab
            })
    }

    fn page_unavailable(&self, offer: &ContinuityOffer, reason: &str) {
        self.continuity.borrow_mut().retry = Some(offer_id(&offer.from, offer.shown_ms));
        self.answer_failed(&offer.app_name, &reason);
    }

    /// The receiving device must hold the workspace. A chip can arrive before the
    /// shared layout. An existing copy of that tab must agree on its app and host.
    fn page_destination(&self, offer: &ContinuityOffer) -> bool {
        let Ok(tab) = offer.tab.parse::<u64>() else {
            return false;
        };
        self.launch.is_some() && crate::apps::window_is_its_page(&offer.app_id)
            && self.handle.read(|tree| {
                tree.workspaces.iter().any(|held| {
                    held.id().to_string() == offer.workspace
                        && held.tabs().find(|window| window.id == tab).is_none_or(|window| {
                            matches!(&window.tile,
                                tilo_desktop_model::TileContent::HostedWindow { host, app_id, .. }
                                if host.eq_ignore_ascii_case(&offer.from) && app_id == &offer.app_id)
                        })
                })
            })
    }

    /// One new window on the receiving device's ordinary profile. Launch checks
    /// workspace admission and the app's signed open-link offering.
    fn open_page(&self, offer: &ContinuityOffer, address: &str) -> Result<(), String> {
        let unavailable = || self.not_opened(&offer.app_id);
        let apps = self.launch.as_ref().ok_or_else(unavailable)?;
        if !self.page_destination(offer)
            || tilo_net::page_to_continue(address).as_deref() != Some(address)
        {
            return Err(t("session-continuity-page-unavailable"));
        }
        let launch = tilo_app_launch::Launch::Package {
            app: offer.app_id.clone(),
            open: Some(tilo_app_launch::Open::Uri(address.to_owned())),
        };
        if crate::documents::link_delivery(&offer.workspace, &launch).is_none() {
            return Err(unavailable());
        }
        let workspace = apps.workspace_named(&offer.workspace);
        self.go_to(offer);
        apps.start_beside(&launch, &workspace, None, None)
            .map_err(|_| unavailable())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reply_needs_the_exact_outstanding_press_and_can_only_use_it_once() {
        let host = DeviceId::new("laptop").unwrap();
        let other = DeviceId::new("other").unwrap();
        let mut receiver = super::super::Across::default();
        assert!(receiver.take_page_reply(&host, &[7; 16]).is_none());
        receiver.pending = Some(Pending {
            request: [7; 16],
            offer: ContinuityOffer {
                from: host.as_str().to_owned(),
                tab: "23".into(),
                workspace: "reading".into(),
                ..Default::default()
            },
            started: Instant::now(),
        });
        assert!(receiver.take_page_reply(&other, &[7; 16]).is_none());
        assert!(receiver.take_page_reply(&host, &[6; 16]).is_none());
        let taken = receiver.take_page_reply(&host, &[7; 16]).unwrap();
        assert_eq!(taken.offer.tab, "23");
        assert!(receiver.take_page_reply(&host, &[7; 16]).is_none());
    }
}
