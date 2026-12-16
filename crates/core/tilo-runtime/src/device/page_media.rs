//! What carries a page's call: the browser that shows the page, never the device that lays its
//! view out.
//!
//! A call is the browser's — its microphone, camera and screen, and the workspace's live
//! session are there — while the view that shows it is laid out where the page's device hosts
//! it. So a step the view asks for goes to the page, over the page's own protocol, and the
//! browser's answer comes back as the status the view reads. Every other device's call is the
//! seat's, as it always was.

use std::sync::Arc;

use tilo_actions::remote::native_media::{
    BROWSER_UNANSWERED, NO_CALL_MEDIA_LANE, PAGE_CARRIES_NO_CALL, Request, page_deadline,
};
use tilo_app_host::collab_app_broker::{
    CallMediaFuture, CallMediaServices, CallReach, MediaRequestContext,
};

use crate::key_sessions::{CallAsked, Pages};

/// This device's apps' calls: a page's view's to the browser that shows it, the rest to `seat`.
pub(crate) struct PageMedia {
    pub(crate) pages: Pages,
    pub(crate) seat: Arc<dyn CallMediaServices>,
}

/// The page's request this future asked: an answer that never comes back to here — the lane
/// dropped the future, or the connection ended — still stops the page waiting for it.
struct GivenUp {
    pages: Pages,
    request_id: u64,
    resolved: bool,
}

impl GivenUp {
    /// The answer is back: dropping this no longer gives the request up.
    fn answered(mut self) {
        self.resolved = true;
    }
}

impl Drop for GivenUp {
    fn drop(&mut self) {
        if !self.resolved {
            self.pages.call_timed_out(self.request_id);
        }
    }
}

impl CallMediaServices for PageMedia {
    fn command(&self, context: MediaRequestContext, request: Request) -> CallMediaFuture {
        // A window's call is this device's own; a run that shows nothing reaches no call, and a
        // page's view only the page the daemon opened for its instance.
        let instance = match context.call_reach() {
            CallReach::Window => return self.seat.command(context, request),
            CallReach::Nothing => {
                return Box::pin(async { Err(NO_CALL_MEDIA_LANE.to_owned()) });
            }
            CallReach::Page(instance) => *instance,
        };
        let held = page_deadline(&request);
        let pid = context.peer_id();
        let (request_id, answered) = match self.pages.ask_call(instance, pid, request) {
            None => return Box::pin(async { Err(PAGE_CARRIES_NO_CALL.to_owned()) }),
            Some(CallAsked::Answered(answer)) => return Box::pin(async { *answer }),
            Some(CallAsked::NoCall { revision }) => {
                let pages = self.pages.clone();
                return Box::pin(async move { pages.no_call((instance, pid), revision).await });
            }
            Some(CallAsked::Asked(request_id, answered)) => (request_id, answered),
        };
        // Each request is held for the time the browser itself may keep it: a watch for its hold,
        // never the reply time of a step, so a quiet call does not give up the steps it carries.
        let pages = self.pages.clone();
        // Armed when the future is made, not on its first poll: the request is already queued
        // here, and a consumer that drops this future before polling it must still stop the
        // page waiting for it.
        let given_up = GivenUp {
            pages: pages.clone(),
            request_id,
            resolved: false,
        };
        Box::pin(async move {
            let outcome = match tokio::time::timeout(held, answered).await {
                Ok(Some(answer)) => answer,
                // The page went before it answered.
                Ok(None) => Err("the browser stopped answering the call".to_owned()),
                // The browser had the step and did not answer in time: the step is given up as
                // unknown, never as a call that ended. An answer that still comes is taken.
                Err(_) => {
                    pages.call_timed_out(request_id);
                    Err(BROWSER_UNANSWERED.to_owned())
                }
            };
            given_up.answered();
            outcome
        })
    }

    fn disconnect(&self, peer_id: u64) {
        // A crashed view leaves no browser sending what it can no longer stop.
        self.pages.disconnected(peer_id);
        self.seat.disconnect(peer_id);
    }
}
