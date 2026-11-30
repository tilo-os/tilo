//! The person's asks of their MCP server reach the action API the desktop's host
//! hands its session, and nobody else's do.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tilo_action_services::mcp_server;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, Pending, ReceiptStatus,
};
use tilo_actions::{InvocationId, InvocationUpdate};

/// An action host that admits every ask and keeps what it admitted.
#[derive(Default)]
pub struct Host {
    admitted: Mutex<Vec<(InvocationId, String)>>,
}

impl Host {
    fn admitted(&self, id: &InvocationId) -> bool {
        self.admitted
            .lock()
            .unwrap()
            .iter()
            .any(|(admitted, _)| admitted == id)
    }
}

impl ActionProvider for Host {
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
        self.admitted
            .lock()
            .unwrap()
            .push((request.invocation, request.target.address.action.clone()));
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Accepted,
        }))
    }

    fn observe(&self, _: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.admitted(id).then(|| {
            InvocationState::new(
                *id,
                InvocationUpdate::Item {
                    invocation: *id,
                    sequence: 1,
                    value: serde_json::json!({"grants": []}),
                },
            )
        })
    }

    fn next_change(&self, _: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        self.admitted(id).then(|| Pending::ready(()))
    }

    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}

pub fn ask(action: &str) -> InvokeRequest {
    InvokeRequest::plain(mcp_server::target(action), serde_json::Map::new())
}

pub fn answer(
    pending: Pending<Result<InvocationReceipt, ActionCallError>>,
) -> Result<InvocationReceipt, ActionCallError> {
    pending
        .wait_timeout(Duration::from_secs(1))
        .ok()
        .flatten()
        .expect("answered at once")
}

#[test]
pub fn the_persons_asks_reach_the_api_the_host_hands_the_session() {
    let (session, _openings) = super::serve("workspace", Arc::default());
    let person = Caller::local_person("ada").in_workspace("workspace");

    let early = answer(session.invoke(&person, ask(mcp_server::SERVER)));
    assert!(
        matches!(early, Err(ActionCallError::Unavailable { .. })),
        "without an API the read says none answers: {early:?}"
    );

    let api = Arc::new(Host::default());
    session.serve_person_api(mcp_server::PROVIDER, api.clone());
    let read = ask(mcp_server::SERVER);
    let id = read.invocation;
    assert!(answer(session.invoke(&person, read)).is_ok());
    let state = session
        .observe(&person, &id)
        .expect("the API answers its read");
    assert!(matches!(state.update, InvocationUpdate::Item { .. }));
    assert!(
        session.next_change(&person, &id).is_some(),
        "the read is followed"
    );
    assert!(answer(session.invoke(&person, ask(mcp_server::STOP))).is_ok());
    assert_eq!(api.admitted.lock().unwrap().len(), 2);

    // An agent the person runs keeps no say over the API, nor does an
    // invocation the API never admitted read through it.
    let agent = person.clone().delegated_to("claude-code");
    let refused = answer(session.invoke(&agent, ask(mcp_server::STOP)));
    assert_eq!(refused.unwrap_err(), ActionCallError::UnknownAction);
    assert_eq!(api.admitted.lock().unwrap().len(), 2);
    assert!(session.observe(&person, &InvocationId::new()).is_none());
}

/// A window asking the shell to show how an agent or a computer connects
/// (Settings' "Connect an agent or computer"), or the link another of the
/// person's devices joins with (its "Add a device"), chooses the host action
/// the person's own card or search does, which the page carries out: one
/// setup and one pairing sheet, wherever they are opened. An agent acting
/// for the person can't ask for either.
#[test]
pub fn a_window_asks_the_shell_for_the_persons_connect_setup_or_pairing_link() {
    use tilo_action_services::session_actions;
    for (shown, chosen) in [
        (
            session_actions::SHOW_CONNECT,
            session_actions::CONNECT_AGENT,
        ),
        (
            session_actions::SHOW_PAIR_DEVICE,
            session_actions::PAIR_DEVICE,
        ),
    ] {
        let mut minter = tilo_desktop_model::IdMinter::new(7);
        let tree = crate::desktop::seed_tree(
            &mut minter,
            tilo_desktop_model::WorkspaceId::new(),
            "Office",
            Vec::new(),
        );
        let handle = crate::desktop::state::DesktopHandle::new(tree, 7);
        let (session, openings) = super::serve("workspace", Arc::default());
        let person = Caller::local_person("ada").in_workspace("workspace");
        let show = || InvokeRequest {
            target: session_actions::target(shown),
            argument: InvokeArgument::Json(serde_json::Map::new()),
            ..ask(mcp_server::SERVER)
        };

        let agent = person.clone().delegated_to("claude-code");
        assert_eq!(
            answer(session.invoke(&agent, show())).unwrap_err(),
            ActionCallError::UnknownAction,
            "{shown}"
        );
        assert!(answer(session.invoke(&person, show())).is_ok(), "{shown}");
        assert!(
            openings.open(&handle, |_, _| Ok(()), |_, _| None),
            "the desktop takes the ask on its next frame"
        );
        assert_eq!(
            handle.take_host_choices(),
            [chosen.to_owned()],
            "{shown}: the choice the person's own card or search makes"
        );
    }
}
