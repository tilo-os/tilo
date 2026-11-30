//! The device's end of a carried shell's line (`tilo_server_protocol::page::carried`): what the
//! shell of a page asks while it shows a person their own desktop on this computer.
//!
//! Their own records are theirs alone: each call on them goes to their browser to be signed and
//! then to their own devices ([`Pages::own_shell_record`]), and this device keeps nothing of what
//! comes back but hands it to the page's process. What the workspace's members share, which this
//! device holds as one of them, is answered here, as the page's person.

use std::sync::{Arc, Mutex};

use tilo_actions::remote::{ActionCallError, ActionProvider as _, Caller};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::page::carried::{
    CarriedAnswer, CarriedAsk, CarriedReply, CarriedRequest,
};
use tilo_server_protocol::page::window::{receive, send};

use super::{ANSWER_WITHIN, Pages};
use crate::key_sessions::SessionHost;

/// Who a carried shell asks for: the page's person, by their root key, in the workspace whose
/// desktop the page shows, and the dispatch of their run here.
pub(super) struct Asking {
    pub(super) pages: Pages,
    pub(super) dispatch: SessionHost,
    pub(super) caller: Caller,
    pub(super) desktop: String,
    pub(super) person: [u8; 32],
}

/// Answer what the shell asks over `line` until it closes, each ask on a thread of its own so a
/// signature the browser takes its time over holds up no other. Nothing is answered before
/// `held` says the page is one this device holds, whose browser can be asked to sign: what the
/// shell asks first waits on the line until then. A page that never opened answers nothing.
pub(super) fn serve(
    asking: Asking,
    (mut line, held): (tilo_socket::Stream, std::sync::mpsc::Receiver<()>),
) {
    let writer = match line.try_clone() {
        Ok(writer) => Arc::new(Mutex::new(writer)),
        Err(error) => {
            tracing::warn!(%error, "a carried shell's line could not be answered");
            return;
        }
    };
    let asking = Arc::new(asking);
    let served = std::thread::Builder::new()
        .name("page-carried".into())
        .spawn(move || {
            if held.recv().is_err() {
                return;
            }
            loop {
                let request = match receive::<CarriedRequest>(&mut line) {
                    Ok(Some(request)) => request,
                    Ok(None) => return,
                    Err(error) => {
                        tracing::warn!(%error, "a carried shell asked something unreadable");
                        return;
                    }
                };
                let (asking, writer) = (Arc::clone(&asking), Arc::clone(&writer));
                let answering = std::thread::Builder::new()
                    .name("page-carried-ask".into())
                    .spawn(move || {
                        let answer = CarriedAnswer {
                            id: request.id,
                            answer: answer(&asking, request.ask),
                        };
                        let sent = send(&mut *writer.lock_recover(), &answer);
                        if let Err(error) = sent {
                            tracing::debug!(%error, "a carried shell closed before its answer");
                        }
                    });
                if let Err(error) = answering {
                    tracing::warn!(%error, "a carried shell's ask was not answered");
                }
            }
        });
    if let Err(error) = served {
        tracing::warn!(%error, "a carried shell's line was not served");
    }
}

/// What `ask` is answered.
fn answer(asking: &Asking, ask: CarriedAsk) -> Result<CarriedReply, ActionCallError> {
    match ask {
        CarriedAsk::OwnRecord { action, argument } => {
            let call = [
                collab_types::ShellRecordCall::Read,
                collab_types::ShellRecordCall::Write,
            ]
            .into_iter()
            .find(|call| call.action() == action)
            .ok_or(ActionCallError::UnknownAction)?;
            tilo_rt::part()
                .handle()
                .block_on(asking.pages.own_shell_record(
                    &asking.desktop,
                    &asking.person,
                    (call, argument),
                ))
                .map(|receipt| CarriedReply::Receipt(Box::new(receipt)))
        }
        CarriedAsk::Catalogue(query) => {
            match asking
                .dispatch
                .query(&asking.caller, *query)
                .wait_timeout(ANSWER_WITHIN)
            {
                Ok(Some(answered)) => answered.map(|page| CarriedReply::Catalogue(Box::new(page))),
                Ok(None) | Err(_) => Err(ActionCallError::Unavailable {
                    reason: "the device did not answer in time".into(),
                }),
            }
        }
    }
}
