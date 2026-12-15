//! From the person's other device to this desktop. A drag may wait for
//! its contents, so recheck the hand-over at delivery as well as arrival.

use super::{
    CARRIED_HERE, CONTENT_WAIT, CarriedDrag, Compositor, DeviceId, Drive, Driven, InputLease,
    Instant, LATENCY_SAMPLES, Landing, RemoteInput, SharedInput, Shell, State, allowed, injected,
    other_device, wire,
};
use tilo_lock::MutexRecover as _;
use tilo_ui_base::dnd::DragPayload;
use ui::widget::drag_bus;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Driver {
    device: DeviceId,
    nonce: [u8; 16],
}

pub(super) struct Arrival {
    by: Driver,
    what: Drive,
    issued_ms: u64,
}

pub(super) struct ResourceDrag {
    button: u32,
    payload: DragPayload,
}

enum Step {
    Cancel,
    Input(RemoteInput, u64),
    Drop(DragPayload, u64),
    Resource(ResourceDrag, String),
    Content(Vec<(String, Vec<u8>)>, u32),
}

fn permitted(lease: &InputLease, what: &Drive) -> bool {
    match what {
        Drive::Input(event) => allowed(lease, event),
        Drive::Carried(_) | Drive::CarriedBy { .. } => lease.allow_pointer,
        Drive::Cancel => true,
    }
}

impl State {
    /// The desktop's cancellation path cannot finish a click or drop.
    fn cancel_driver(&mut self) -> Option<Step> {
        self.driver.take()?;
        self.on_bus = None;
        self.landing = None;
        Some(Step::Cancel)
    }

    /// An interruption also withdraws anything still waiting for
    /// the preceding drag to land.
    pub(super) fn interrupt(&mut self, device: &DeviceId) {
        self.incoming.retain(|arrival| arrival.by.device != *device);
        if let Some(driver) = self.driver.as_ref().filter(|d| d.device == *device) {
            self.incoming.push_front(Arrival {
                by: driver.clone(),
                what: Drive::Cancel,
                issued_ms: 0,
            });
        }
    }
}

impl SharedInput {
    pub(super) fn queue(&self, state: &mut State, source: DeviceId, driven: Driven) {
        let nonce = driven.lease_nonce;
        if !self.admits(state, &source, &nonce, |lease| {
            permitted(lease, &driven.what)
        }) {
            return;
        }
        if matches!(driven.what, Drive::Cancel) {
            state.interrupt(&source);
            return;
        }
        // Behind a stalled content read, discard a broken gesture
        // together. Keeping only the last release can make a drop.
        if state.incoming.len() >= 4096 {
            state.incoming.clear();
            if let Some(driver) = state.driver.clone() {
                state.interrupt(&driver.device);
            }
            return;
        }
        state.incoming.push_back(Arrival {
            by: Driver {
                device: source,
                nonce,
            },
            what: driven.what,
            issued_ms: driven.issued_ms,
        });
    }

    fn next(&self, permitted_now: bool, shell: Option<&Shell<'_>>) -> Option<Step> {
        let mut state = self.state.lock_recover();
        if state.driver.is_none() && state.incoming.is_empty() {
            return None;
        }
        if !permitted_now || !self.continuity.display_input_permitted() {
            state.incoming.clear();
            return state.cancel_driver();
        }
        let current = |by: &Driver| {
            self.admits(&state, &by.device, &by.nonce, |_| true)
                && state
                    .layout
                    .displays
                    .iter()
                    .any(|d| d.device == by.device.as_str() && other_device(d))
        };
        if state.driver.as_ref().is_some_and(|by| !current(by)) {
            return state.cancel_driver();
        }
        while let Some(entry) = state.incoming.front() {
            let by = &entry.by;
            if !self.admits(&state, &by.device, &by.nonce, |lease| {
                permitted(lease, &entry.what)
            }) {
                state.incoming.pop_front();
                continue;
            }
            if state.driver.as_ref().is_some_and(|prior| prior != by) {
                return state.cancel_driver();
            }
            if state.driver.is_none() {
                // A crossing always starts with the driver's pointer. A
                // release from an interrupted chord cannot start one.
                if !matches!(entry.what, Drive::Input(RemoteInput::PointerMotion { .. }))
                    || !state.layout.displays.iter().any(|display| {
                        display.device == by.device.as_str() && other_device(display)
                    })
                {
                    state.incoming.pop_front();
                    continue;
                }
                let owner = by.clone();
                if state.entered.insert(owner.nonce) {
                    state.arrived = true;
                }
                state.driver = Some(owner);
            }
            let arrival = state.incoming.pop_front()?;
            let step = Self::resolve(&mut state, arrival, shell);
            drop(state);
            return step;
        }
        drop(state);
        None
    }

    fn resolve(state: &mut State, arrival: Arrival, shell: Option<&Shell<'_>>) -> Option<Step> {
        let (drag, button) = match &arrival.what {
            Drive::Cancel => return state.cancel_driver(),
            Drive::Input(event) => {
                if let RemoteInput::PointerButton {
                    button,
                    pressed: false,
                } = *event
                    && let Some(drag) = state.on_bus.take_if(|drag| drag.button == button)
                {
                    return Some(Step::Drop(drag.payload, arrival.issued_ms));
                }
                return Some(Step::Input(*event, arrival.issued_ms));
            }
            Drive::Carried(drag) => (drag, wire::PRIMARY),
            Drive::CarriedBy { button, drag } => (drag, *button),
        };
        let Some(shell) = shell else {
            state.incoming.push_front(arrival);
            return None;
        };
        match drag {
            CarriedDrag::Resource {
                kind,
                address,
                label,
            } => {
                let payload = DragPayload::Custom {
                    kind: kind.clone(),
                    blob: address.as_bytes().to_vec(),
                };
                Some(Step::Resource(
                    ResourceDrag { button, payload },
                    label.clone(),
                ))
            }
            CarriedDrag::Content { workspace, offers } => {
                let content = (shell.content)(workspace).and_then(|store| {
                    offers
                        .iter()
                        .map(|offer| Some((offer.mime.clone(), store.read(&offer.reference)?)))
                        .collect::<Option<Vec<_>>>()
                });
                if let Some(offer) = content {
                    state.landing = None;
                    return Some(Step::Content(offer, button));
                }
                let since = state
                    .landing
                    .get_or_insert_with(|| Landing {
                        since: Instant::now(),
                    })
                    .since;
                if since.elapsed() >= CONTENT_WAIT {
                    tracing::warn!("a carried drag ended before its contents arrived");
                    return state.cancel_driver();
                }
                state.incoming.push_front(arrival);
                None
            }
        }
    }

    fn recorded(&self, issued_ms: u64) {
        let mut state = self.state.lock_recover();
        if state.latency.len() == LATENCY_SAMPLES {
            state.latency.pop_front();
        }
        state
            .latency
            .push_back(tilo_clock::unix_now_ms().saturating_sub(issued_ms));
        state.injected = state.injected.saturating_add(1);
    }

    /// A pass without the shell can still take every ordinary input.
    pub(crate) fn inject(&self, compositor: &mut Compositor, shell: Option<&Shell<'_>>) {
        while let Some(step) = self.next(compositor.accepts_shared_input(), shell) {
            match step {
                Step::Cancel => {
                    if on_bus() {
                        drag_bus::end(None);
                    }
                    if let Err(error) = compositor.cancel_shared_input() {
                        tracing::warn!(%error, "a device's input did not end cleanly");
                    }
                }
                Step::Input(event, issued_ms) => match compositor.shared_input(injected(event)) {
                    Ok(true) => self.recorded(issued_ms),
                    Ok(false) => {}
                    Err(error) => tracing::warn!(%error, "a device's input could not be delivered"),
                },
                Step::Drop(payload, issued_ms) if on_bus() => {
                    let pointer = compositor.pointer_location().into();
                    drag_bus::end(Some(drag_bus::Landed {
                        source: CARRIED_HERE.to_owned(),
                        payload,
                        pointer,
                    }));
                    self.recorded(issued_ms);
                }
                Step::Resource(drag, label) if drag_bus::current().is_none() => {
                    drag_bus::publish(drag_bus::InFlight {
                        source: CARRIED_HERE.to_owned(),
                        payload: drag.payload.clone(),
                        label,
                        pointer: compositor.pointer_location().into(),
                        runs: Vec::new(),
                    });
                    let mut state = self.state.lock_recover();
                    state.on_bus = Some(drag);
                    state.landed = state.landed.saturating_add(1);
                }
                Step::Content(offer, button) => match compositor.carry_shared_drag(offer, button) {
                    Ok(true) => {
                        let mut state = self.state.lock_recover();
                        state.landed = state.landed.saturating_add(1);
                    }
                    Ok(false) => tracing::debug!("the other screen cannot take the drag"),
                    Err(error) => tracing::warn!(%error, "the drag could not continue here"),
                },
                Step::Resource(..) | Step::Drop(..) => {}
            }
        }
        if on_bus() {
            drag_bus::moved(
                compositor.pointer_location().into(),
                (CARRIED_HERE.to_owned(), ui::kurbo::Rect::default()),
            );
        }
    }
}

fn on_bus() -> bool {
    drag_bus::current().is_some_and(|flight| flight.source == CARRIED_HERE)
}

#[cfg(test)]
mod tests {
    use super::super::{point_event, release, tests::laptop_beside_phone};
    use super::*;

    #[test]
    fn a_pending_drop_cannot_outlive_its_grant_or_move_to_another_driver() {
        for stop in [
            "disconnect",
            "local input",
            "grant replaced",
            "permission withdrawn",
        ] {
            let (shared, _, phone) = laptop_beside_phone();
            shared.continuity.read(&serde_json::Map::new());
            let mut state = shared.state.lock_recover();
            let mut lease = state.leases.remove(&phone).unwrap();
            std::mem::swap(&mut lease.controller, &mut lease.target);
            let nonce = lease.nonce;
            state.issued.insert(nonce, lease.clone());
            let receive = |state: &mut State, what| {
                shared.queue(
                    state,
                    phone.clone(),
                    Driven {
                        lease_nonce: nonce,
                        what,
                        issued_ms: tilo_clock::unix_now_ms(),
                    },
                );
            };
            receive(&mut state, Drive::Input(point_event((10.0, 10.0))));
            receive(
                &mut state,
                Drive::Carried(CarriedDrag::Resource {
                    kind: "resource".into(),
                    address: "notes.page:one".into(),
                    label: "Note".into(),
                }),
            );
            receive(&mut state, Drive::Input(release(wire::PRIMARY)));
            drop(state);
            assert!(matches!(shared.next(true, None), Some(Step::Input(..))));
            assert!(
                shared.next(true, None).is_none(),
                "the drag waits for the shell"
            );
            let mut state = shared.state.lock_recover();
            assert_eq!(state.incoming.len(), 2);
            match stop {
                "disconnect" => state.interrupt(&phone),
                "local input" => {}
                "grant replaced" => {
                    state.issued.clear();
                    lease.nonce = [6; 16];
                    state.issued.insert(lease.nonce, lease);
                }
                _ => shared.continuity.read(
                    serde_json::json!({
                        "continuity": { "display_input": false }
                    })
                    .as_object()
                    .unwrap(),
                ),
            }
            drop(state);
            assert!(
                matches!(shared.next(stop != "local input", None), Some(Step::Cancel)),
                "{stop}"
            );
            assert!(shared.next(true, None).is_none(), "{stop}");
            assert!(shared.state.lock_recover().incoming.is_empty(), "{stop}");
        }
    }
}
