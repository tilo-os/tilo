#[allow(
    clippy::wildcard_imports,
    reason = "one part of admission: its shared state and imports reach this through the parent glob"
)]
use super::*;

use tilo_actions::remote::asked::{AskedFacts, Take};

/// Why an admission did not admit an invocation: a reason of its own, or the person's yes it
/// waits for, with what they are shown when the dispatch keeps the call as its asked record.
#[derive(Debug)]
pub(crate) enum Refusal {
    Reason(String),
    /// Refused as the answer itself states it: a Store disclosure that does not read as it
    /// would leave, which is no ask.
    Error(tilo_actions::remote::ActionCallError),
    Asks(Box<AskedFacts>),
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::Reason(reason)
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self::Reason(reason.to_owned())
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Reason(reason) => f.write_str(reason),
            Self::Error(error) => write!(f, "{error}"),
            Self::Asks(_) => f.write_str(tilo_actions::remote::CONFIRMATION_REQUIRED_CODE),
        }
    }
}

impl Refusal {
    /// The refusal as the caller receives it: an ask keeps every fact it shows the person.
    pub(crate) fn into_call_error(self) -> tilo_actions::remote::ActionCallError {
        match self {
            Self::Reason(reason) => super::action_provider::refusal(reason),
            Self::Error(error) => error,
            Self::Asks(facts) => tilo_actions::remote::ActionCallError::ConfirmationRequired(facts),
        }
    }
}

/// What the person types to allow an action whose contract asks for `phrase`.
fn phrase_take(phrase: &str) -> Take {
    Take {
        label: format!("Type “{phrase}” to confirm"),
        secret: false,
        shown: false,
        initial: None,
        chord: false,
    }
}

/// What the person reads of a call of `action` with `argument` (the wire argument: typed JSON
/// behind [`tilo_actions::ARGUMENTS_JSON_PREFIX`]) before they answer its ask: each
/// argument its declaration shows (`ActionContract::shows`), labelled as its parameter is
/// published, in their language. Read from the call alone, with no call into the app, so the
/// ask reads the same whether or not the app is running. A secret is shown withheld. Arguments
/// that do not read as the declaration's are shown as the call carries them, so the person never
/// answers an ask that hides what the call would do; withheld whole where the action shows a
/// secret.
fn shown_facts(
    action: &ActionDescriptor,
    argument: Option<&str>,
) -> Vec<tilo_actions::remote::asked::Fact> {
    use tilo_actions::remote::asked::{Fact, ShownAs};
    let Some(json) =
        argument.and_then(|argument| argument.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX))
    else {
        return Vec::new();
    };
    let arguments: serde_json::Map<String, serde_json::Value> = match serde_json::from_str(json) {
        Ok(arguments) => arguments,
        Err(error) => {
            tracing::warn!(
                action = %action.address.action,
                %error,
                "a call's arguments do not read as its action declares; its ask shows them as carried"
            );
            if action.contract.shows.is_empty() {
                return Vec::new();
            }
            let secret = action
                .contract
                .shows
                .iter()
                .any(|shown| shown.render == ShownAs::Secret);
            return vec![Fact::new(
                action.action_label.clone(),
                if secret {
                    "••••••".to_owned()
                } else {
                    json.to_owned()
                },
            )];
        }
    };
    action
        .contract
        .shows
        .iter()
        .filter_map(|shown| {
            let value = arguments.get(&shown.param)?;
            let value = match &shown.field {
                Some(field) => value.get(field)?,
                None => value,
            };
            let label = action
                .params
                .iter()
                .find(|param| *param.name == *shown.param)
                .and_then(|param| param.schema.as_deref())
                .and_then(|schema| schema.get("title"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&shown.param)
                .to_owned();
            let value = match (shown.render, value) {
                (ShownAs::Secret, _) => "••••••".to_owned(),
                (_, serde_json::Value::String(text)) => text.clone(),
                (_, serde_json::Value::Null) => return None,
                (_, other) => other.to_string(),
            };
            Some(Fact::new(label, value))
        })
        .collect()
}

/// What the ask of a call of `action` with `argument` shows and takes: what its declaration
/// names the person reads ([`tilo_actions::ActionContract::shows`]), where it names any, and
/// what they type where they answer it (a site's user name and password), which reaches the
/// action with their approve and never as an argument.
fn shown_on_ask(action: &ActionDescriptor, argument: Option<&str>, facts: &mut AskedFacts) {
    let declared = shown_facts(action, argument);
    if !declared.is_empty() {
        facts.facts = declared;
    }
    facts.takes.extend(action.contract.takes.iter().cloned());
}

/// What the person reads when `caller`'s call of `action` with `argument` waits for their yes
/// under `policy`: who asks, what it acts on, what the call shows and what they type to answer.
pub(crate) fn asked_facts(
    caller: Option<&tilo_actions::remote::Caller>,
    action: &ActionDescriptor,
    policy: &tilo_actions::ConfirmationPolicy,
    argument: Option<&str>,
    effects: &[tilo_actions::remote::asked::DeclaredEffect],
) -> AskedFacts {
    let facts = AskedFacts::by(
        caller
            .map(tilo_workspace_service::workspaces::asking::asked_by)
            .unwrap_or_default(),
    );
    // The arguments the call would run with, as the action's declaration draws them: what the
    // person reads of it, and the fields they may change before they answer.
    let mut facts = super::super::approval::described(
        facts,
        action.clone(),
        &tilo_actions::remote::InvokeArgument::from_slot(argument),
    );
    facts.effects = effects.to_vec();
    shown_on_ask(action, argument, &mut facts);
    if let tilo_actions::ConfirmationPolicy::Phrase { phrase } = policy {
        facts.takes.push(phrase_take(phrase));
    }
    facts
}

/// The parts of an invocation its ask is decided on.
pub(super) struct Asking<'a> {
    pub(super) request: Option<&'a tilo_actions::remote::InvokeRequest>,
    pub(super) caller: Option<&'a tilo_actions::remote::Caller>,
    pub(super) argument: Option<&'a str>,
    pub(super) actor: &'a BrokerActor,
    pub(super) token: Option<&'a str>,
    /// This call is the person's own press in an app's window
    /// ([`super::super::published_invocation::InvocationCaller::the_persons_press`]): their
    /// press is the yes it runs on, and any ask it makes is the call the app's runtime makes of
    /// itself as its child, which arrives asking.
    pub(super) pressed: bool,
}

impl AppBrokerState {
    /// Whether `offered` waits for the person's yes before it runs, and whether this call carries
    /// it: the one decision for an action that asks, for an ask the workspace's grants leave to
    /// the person (`asks`), for the person's press that waits for their yes
    /// ([`tilo_actions::remote::InvokeRequest::asks`], which only ever adds an ask), and for what
    /// the store has a person approve on a trusted sheet.
    ///
    /// A call nobody approved is refused with what the person is shown, and the dispatch that
    /// carried it keeps it as its asked record; the same call comes back with their approve
    /// ([`tilo_actions::remote::InvokeRequest::approval`]), carrying the phrase they typed where
    /// the action asks for one. A one-use confirmation token minted for this call answers it too.
    /// Answers `true` when the call needed a yes and has one, `false` when it needed none.
    pub(super) fn asks_first(
        &self,
        peer_id: u64,
        offered: &(PublishedSurface, ActionDescriptor),
        inputs: &Asking<'_>,
        asks: bool,
    ) -> Result<bool, Refusal> {
        let (surface, action) = offered;
        let store = requires_store_approval(&surface.app_id, &action.address.action);
        let policy = action.contract.confirmation_for_argument(inputs.argument);
        let asks = asks || inputs.request.is_some_and(|request| request.asks);
        if !asks && !store && matches!(policy, tilo_actions::ConfirmationPolicy::None) {
            return Ok(false);
        }
        // The person's own press of an app's action is the yes it runs on. The app's runtime
        // asks, where it must, on the call it makes of itself as its child, which arrives with
        // `asks` set and is the call the dispatch keeps as the asked record. Asking here as well
        // would keep the press itself waiting instead of handing it back to run, and its answer
        // would answer the press without running what it does.
        if inputs.pressed
            && inputs
                .request
                .is_some_and(|request| request.on_behalf_of.is_none())
            && !asks
            && !store
            && !matches!(policy, tilo_actions::ConfirmationPolicy::Phrase { .. })
        {
            return Ok(false);
        }
        let target = tilo_actions::remote::RemoteActionTarget {
            provider: inputs.request.map_or_else(
                || surface.app_id.clone(),
                |request| request.target.provider.clone(),
            ),
            address: tilo_actions::ActionAddress::new(
                &action.address.resource,
                &action.address.action,
            ),
        };
        let effects = inputs.caller.map_or_else(Vec::new, |caller| {
            self.worded_effects(
                caller,
                &tilo_workspace_records::effects::declared_effects(&target),
            )
        });
        let facts = || asked_facts(inputs.caller, action, &policy, inputs.argument, &effects);
        // A token minted for this very call answers for it where nobody's approve came back.
        if let Some(token) = inputs.token
            && inputs
                .request
                .and_then(|request| request.approval())
                .is_none()
        {
            self.confirmation_grant_answers(peer_id, offered, inputs, token)?;
            return Ok(true);
        }
        let Some(request) = inputs.request else {
            return Err(Refusal::Asks(Box::new(facts())));
        };
        // A disclosure that does not read as it would leave is refused with why, rather than
        // put to the person as a call nobody can show them.
        let disclosure = if store && request.approval().is_none() {
            let caller = inputs.caller.ok_or_else(|| {
                Refusal::Reason("a Store disclosure is shown only to the person it asks".into())
            })?;
            Some(
                super::super::approval::store_disclosure(caller, request)
                    .map_err(Refusal::Error)?,
            )
        } else {
            None
        };
        match tilo_actions::remote::asked::approved_or_asks(request, || {
            let mut facts = facts();
            if let Some(disclosure) = &disclosure {
                facts.facts.extend(disclosure.facts());
            }
            facts
        }) {
            Ok(()) => {}
            Err(tilo_actions::remote::ActionCallError::ConfirmationRequired(facts)) => {
                return Err(Refusal::Asks(facts));
            }
            Err(refused) => return Err(Refusal::Reason(refused.to_string())),
        }
        // Approved: where the action asks for a phrase, what they typed is that phrase.
        if let tilo_actions::ConfirmationPolicy::Phrase { phrase } = &policy
            && request
                .approval()
                .and_then(|approval| approval.typed.first())
                .map(|typed| typed.as_str())
                != Some(phrase.as_str())
        {
            return Err(Refusal::Reason(format!("what was typed is not “{phrase}”")));
        }
        Ok(true)
    }

    /// Whether the one-use confirmation `token` was minted for exactly this call: spent here
    /// either way.
    fn confirmation_grant_answers(
        &self,
        peer_id: u64,
        (surface, action): &(PublishedSurface, ActionDescriptor),
        inputs: &Asking<'_>,
        token: &str,
    ) -> Result<(), Refusal> {
        let grant = self
            .confirmation_grants
            .lock()
            .map_err(|_| "the confirmation registry is unavailable")?
            .remove(token)
            .ok_or("the confirmation token is unknown or already used")?;
        let mismatched = (requires_store_approval(&surface.app_id, &action.address.action)
            && !grant.person_approved)
            || grant.expires < tilo_clock::now()
            || grant.peer_id != peer_id
            || grant.resource != action.address.resource
            || grant.action != action.address.action
            || grant.argument_digest != argument_digest(inputs.argument)
            || grant.actor != *inputs.actor.actor();
        if mismatched {
            return Err(
                "the confirmation token is expired or does not match this invocation".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::remote::asked::{Shown, ShownAs};

    /// The Browser's `sign_in` on a page, as its declaration publishes it.
    fn sign_in() -> ActionDescriptor {
        ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new("tl:so.tilo.browser:page-1", "sign_in"),
            resource_kind: "Page".into(),
            resource_label: "Page".into(),
            action_label: "Sign in to the site".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Effect,
            params: Vec::new(),
            contract: tilo_actions::ActionContract {
                kind: tilo_actions::ActionKind::Outside,
                confirmation: tilo_actions::ConfirmationPolicy::Confirm,
                shows: ["site", "realm"]
                    .map(|param| Shown {
                        param: param.into(),
                        field: None,
                        render: ShownAs::Text,
                    })
                    .into(),
                takes: vec![
                    Take {
                        label: "User name".into(),
                        ..Take::default()
                    },
                    Take {
                        label: "Password".into(),
                        secret: true,
                        ..Take::default()
                    },
                ],
                ..Default::default()
            },
            input: InputSpec::None,
            view: None,
        }
    }

    /// A site's sign-in asks the person with the site and its realm read from the call, and has
    /// them type a user name and a password; the call itself carries neither.
    #[test]
    fn a_sign_in_shows_the_site_and_takes_the_password_as_a_secret() {
        let argument = format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            r#"{"id":4,"asker":"a1","site":"https://intranet.example","realm":"Staff","proxy":"false"}"#
        );
        let mut facts = AskedFacts::default();
        shown_on_ask(&sign_in(), Some(&argument), &mut facts);
        let shown: Vec<(&str, &str)> = facts
            .facts
            .iter()
            .map(|fact| (fact.label.as_str(), fact.value.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("site", "https://intranet.example"), ("realm", "Staff")],
            "what the declaration shows, in its order, and nothing else of the call"
        );
        let takes: Vec<(&str, bool)> = facts
            .takes
            .iter()
            .map(|take| (take.label.as_str(), take.secret))
            .collect();
        assert_eq!(takes, [("User name", false), ("Password", true)]);
        assert!(
            facts.answered_where_asked(),
            "a password is typed only on the device that asked"
        );
    }

    /// The person's press that waits for their yes (`asks`) is asked though the action's contract
    /// asks nobody; a call that does not say so is asked all the same where the contract asks.
    /// The flag only ever adds an ask: no caller skips one by leaving it out.
    #[test]
    fn a_press_that_asks_adds_an_ask_and_skips_none() {
        let state =
            AppBrokerState::test_state_only(None, crate::services::ProcessServices::default());
        let surface = PublishedSurface {
            peer_id: 1,
            app_id: "so.tilo.browser".into(),
            route: tilo_broker_core::CrdtRoute::app("so.tilo.browser", "cluster"),
            actions: Vec::new(),
            live: true,
        };
        let actor = BrokerActor::person("ada");
        let decide = |action: &ActionDescriptor, asks: bool| {
            let request = tilo_actions::remote::InvokeRequest {
                asks,
                ..tilo_actions::remote::InvokeRequest::plain(
                    tilo_actions::remote::RemoteActionTarget {
                        provider: "so.tilo.browser".into(),
                        address: tilo_actions::ActionAddress::new(
                            &action.address.resource,
                            &action.address.action,
                        ),
                    },
                    serde_json::Map::new(),
                )
            };
            let inputs = Asking {
                request: Some(&request),
                caller: None,
                argument: None,
                actor: &actor,
                token: None,
                pressed: false,
            };
            state
                .asks_first(1, &(surface.clone(), action.clone()), &inputs, false)
                .map_err(|refused| matches!(refused, Refusal::Asks(_)))
        };
        let mut unasked = sign_in();
        unasked.contract.confirmation = tilo_actions::ConfirmationPolicy::None;
        assert_eq!(decide(&unasked, false), Ok(false), "nobody is asked");
        assert_eq!(
            decide(&unasked, true),
            Err(true),
            "the press waits for their yes"
        );
        assert_eq!(
            decide(&sign_in(), false),
            Err(true),
            "what the contract asks is asked though the call does not say so"
        );
    }

    /// A press of the person's in an app's window runs on their press, never on another yes: the
    /// dispatch admits the press its runtime announces without asking, so it hands it back and
    /// the app runs it. The call the runtime makes of itself as its child arrives asking, and is
    /// asked, which is the one the dispatch keeps as the asked record.
    #[test]
    fn a_persons_own_press_is_not_asked_again() {
        let state =
            AppBrokerState::test_state_only(None, crate::services::ProcessServices::default());
        let surface = PublishedSurface {
            peer_id: 1,
            app_id: "so.tilo.browser".into(),
            route: tilo_broker_core::CrdtRoute::app("so.tilo.browser", "cluster"),
            actions: Vec::new(),
            live: true,
        };
        let actor = BrokerActor::person("ada");
        // The press's announcement: the app's call of its own action, continuing nothing.
        let decide = |asks: bool, pressed: bool, continuing: bool| {
            let mut request = tilo_actions::remote::InvokeRequest {
                asks,
                ..tilo_actions::remote::InvokeRequest::plain(
                    tilo_actions::remote::RemoteActionTarget {
                        provider: "so.tilo.browser".into(),
                        address: tilo_actions::ActionAddress::new(
                            "tl:so.tilo.browser:page-1",
                            "sign_in",
                        ),
                    },
                    serde_json::Map::new(),
                )
            };
            request.on_behalf_of = continuing.then(tilo_actions::InvocationId::new);
            let inputs = Asking {
                request: Some(&request),
                caller: None,
                argument: None,
                actor: &actor,
                token: None,
                pressed,
            };
            state
                .asks_first(1, &(surface.clone(), sign_in()), &inputs, false)
                .map_err(|refused| matches!(refused, Refusal::Asks(_)))
        };
        assert_eq!(
            decide(false, true, false),
            Ok(false),
            "the person's press is the yes it runs on: it is handed back to run"
        );
        assert_eq!(
            decide(true, true, true),
            Err(true),
            "the call the press makes of itself asks, and is asked"
        );
    }

    /// Arguments that do not read as the declaration's are shown as the call carries them, never
    /// left off the ask; where the action shows a secret, they are withheld whole.
    #[test]
    fn an_unreadable_argument_is_shown_as_carried_and_a_secret_withheld() {
        let argument = format!("{}{}", tilo_actions::ARGUMENTS_JSON_PREFIX, "site=intranet");
        let shown = |action: &ActionDescriptor| -> Vec<(String, String)> {
            shown_facts(action, Some(&argument))
                .into_iter()
                .map(|fact| (fact.label, fact.value))
                .collect()
        };
        assert_eq!(
            shown(&sign_in()),
            [("Sign in to the site".to_owned(), "site=intranet".to_owned())]
        );
        let mut secret = sign_in();
        secret.contract.shows[1].render = ShownAs::Secret;
        assert_eq!(
            shown(&secret),
            [("Sign in to the site".to_owned(), "••••••".to_owned())]
        );
    }
}
