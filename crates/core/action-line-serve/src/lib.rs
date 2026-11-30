//! Answering the line wire as a provider: a session's control socket, a console app's socket and
//! its virtio-serial channel each read a line, answer it here as the provider they serve, and
//! write the line this answers.
//!
//! The daemon's socket answers a whole connection here ([`serve_lines`]): its uploads stay open
//! between lines, and a request that waits is answered beside the ones after it. Its callers ask
//! through [`tilo_action_line::LineClient`], the one client of the line wire, which a caller
//! takes without this crate.

use std::time::Duration;

use tilo_action_calls::serve;
use tilo_action_line::{frame_line, line_refusal};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, MAX_REMOTE_WAIT, RemoteActionFrame,
    RemoteActionMessage, refuse,
};

/// The line that answers the frame `line` holds, as [`answer_message`] answers it; a line that
/// holds no frame is refused as `parse_error`.
#[must_use]
pub fn answer_line<H: ActionProvider + Clone + Send + 'static>(
    provider: &H,
    caller: &Caller,
    line: &[u8],
    slack: Duration,
) -> String {
    match RemoteActionFrame::decode(line) {
        Ok(frame) => answer_message(provider, caller, frame.message, slack),
        Err(error) => line_refusal("parse_error", &error.to_string()),
    }
}

/// The line that answers `message` from `caller`: what `provider` answers ([`serve`]), waited for
/// as long as the longest remote wait and `slack` together, else the refusal that says it went
/// unanswered. A message that asks nothing is refused as `parse_error`.
#[must_use]
pub fn answer_message<H: ActionProvider + Clone + Send + 'static>(
    provider: &H,
    caller: &Caller,
    message: RemoteActionMessage,
    slack: Duration,
) -> String {
    let Some(unanswered) = refuse(&message, ActionCallError::Unanswered) else {
        return line_refusal("parse_error", "a frame sent here asks something");
    };
    let answer = serve(provider, caller, message)
        .and_then(|pending| {
            pending
                .wait_timeout(MAX_REMOTE_WAIT.saturating_add(slack))
                .ok()
                .flatten()
        })
        .unwrap_or(unanswered);
    frame_line(answer)
}

/// The line that answers `message` from `caller` once `provider` answers it, however long that
/// takes: a call that still runs is never cut short. A look at how a call stands is the one
/// answered within a bound, as unanswered past it. An answer the provider abandons is refused,
/// as [`serve`] refuses it. A message that asks nothing is refused as `parse_error`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn answer_whenever<H: ActionProvider + Clone + Send + 'static>(
    provider: &H,
    caller: &Caller,
    message: RemoteActionMessage,
) -> String {
    let Some(unanswered) = refuse(&message, ActionCallError::Unanswered) else {
        return line_refusal("parse_error", "a frame sent here asks something");
    };
    // A look at how a call stands is answered within the longest remote wait: asked again then,
    // it goes on from where it was, while the call it looks at runs on.
    let looks = matches!(message, RemoteActionMessage::Observe { .. });
    let answer = serve(provider, caller, message)
        .and_then(|pending| {
            if looks {
                pending
                    .wait_timeout(MAX_REMOTE_WAIT.saturating_add(LOOK_SLACK))
                    .ok()
                    .flatten()
            } else {
                pending.wait()
            }
        })
        .unwrap_or(unanswered);
    frame_line(answer)
}

/// What a look at a call ([`answer_whenever`]) is given past the longest remote wait before it
/// is answered as unanswered, for its provider to answer it itself.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const LOOK_SLACK: Duration = Duration::from_secs(2);

#[cfg(not(target_arch = "wasm32"))]
mod lines;
#[cfg(unix)]
pub mod link;
#[cfg(not(target_arch = "wasm32"))]
pub mod shells;
#[cfg(not(target_arch = "wasm32"))]
pub use lines::{CallLanes, Ending, Take, serve_lines, serve_lines_with};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value};
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};
    use tilo_actions::api::ActionAddress;
    use tilo_actions::remote::{
        ActionProvider, CataloguePage, CatalogueQuery, HostedContentPuts, InvocationReceipt,
        InvocationState, Pending,
    };
    use tilo_actions::remote::{InvokeRequest, RemoteActionTarget};
    use tilo_actions::remote::{ReceiptStatus, TestProvider};
    use tilo_actions::{InvocationId, InvocationUpdate};

    /// A provider that keeps every invocation it started, whoever asks, and records the caller
    /// each look at one came from: what shows which caller a follow was answered as.
    #[derive(Clone, Default)]
    struct Recording {
        states: Arc<Mutex<HashMap<InvocationId, InvocationState>>>,
        looked: Arc<Mutex<Vec<Caller>>>,
    }

    impl Recording {
        fn looked(&self) -> Vec<Caller> {
            self.looked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    impl ActionProvider for Recording {
        fn query(
            &self,
            _: &Caller,
            _: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Ok(CataloguePage::default()))
        }

        fn invoke(
            &self,
            _: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            let invocation = request.invocation;
            let state = InvocationState::new(invocation, InvocationUpdate::Accepted { invocation });
            let receipt = state.receipt();
            self.states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(invocation, state);
            Pending::ready(Ok(receipt))
        }

        fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
            self.looked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(caller.clone());
            self.states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(id)
                .cloned()
        }

        fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// What a connection wrote.
    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Written {
        fn text(&self) -> String {
            String::from_utf8_lossy(
                &self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            )
            .into_owned()
        }
    }

    impl std::io::Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_line_is_answered_by_the_provider_or_refused() {
        let provider = Arc::new(TestProvider::new());
        let caller = Caller::local_app("console");
        let request = InvokeRequest::plain(
            RemoteActionTarget {
                provider: "installer".into(),
                address: ActionAddress::new("installer", "next"),
            },
            Map::new(),
        );
        let invocation = request.invocation;
        let line = frame_line(RemoteActionMessage::Invoke(request));
        let answer = answer_line(&provider, &caller, line.as_bytes(), Duration::ZERO);
        let RemoteActionMessage::Receipt(receipt) = RemoteActionFrame::decode(answer.as_bytes())
            .unwrap()
            .message
        else {
            panic!("no receipt: {answer}");
        };
        assert_eq!(receipt.invocation, invocation);
        assert!(matches!(receipt.status, ReceiptStatus::Completed { .. }));
        assert_eq!(provider.asked().len(), 1);

        let refused: Value =
            serde_json::from_str(&answer_line(&provider, &caller, b"{}", Duration::ZERO)).unwrap();
        assert_eq!(refused["err"]["code"], "parse_error");
        let answered = frame_line(RemoteActionMessage::Receipt(receipt));
        let refused: Value = serde_json::from_str(&answer_line(
            &provider,
            &caller,
            answered.as_bytes(),
            Duration::ZERO,
        ))
        .unwrap();
        assert_eq!(refused["err"]["code"], "parse_error");
    }

    /// A follow is answered on the connection that made the call, as the caller that made it:
    /// a connection still follows what it asked when it asks again, and another connection's
    /// look at that call is refused where it stands instead of being asked of a provider as
    /// that connection's caller.
    #[test]
    fn a_follow_is_answered_on_the_connection_that_made_the_call() {
        let provider = Recording::default();
        let caller = Caller::local_person("ada");
        let request = InvokeRequest::plain(
            RemoteActionTarget {
                provider: "installer".into(),
                address: ActionAddress::new("installer", "next"),
            },
            Map::new(),
        );
        let invocation = request.invocation;
        let observe = |correlation| RemoteActionMessage::Observe {
            correlation,
            invocation,
            wait_ms: None,
            seen: None,
        };
        let asked = format!(
            "{}\n{}\n",
            frame_line(RemoteActionMessage::Invoke(request)),
            frame_line(observe(1)),
        );
        let written = Written::default();
        serve_lines_with(
            |_| Ok((provider.clone(), caller.clone())),
            &HostedContentPuts::default(),
            None,
            Cursor::new(asked.into_bytes()),
            written.clone(),
            None,
            None,
        );
        assert_eq!(
            provider.looked(),
            [caller],
            "the follow is answered as the caller that made the call"
        );
        assert!(
            !written.text().contains("\"err\""),
            "the follow is answered: {}",
            written.text()
        );

        let elsewhere = Written::default();
        serve_lines_with(
            |_| Ok((provider.clone(), Caller::local_person("eve"))),
            &HostedContentPuts::default(),
            None,
            Cursor::new(format!("{}\n", frame_line(observe(2))).into_bytes()),
            elsewhere.clone(),
            None,
            None,
        );
        assert_eq!(
            provider.looked().len(),
            1,
            "another connection's follow reaches no provider as its caller"
        );
        assert!(
            elsewhere.text().contains("\"state\":null"),
            "and is answered that it knows no such call: {}",
            elsewhere.text()
        );
    }
}
