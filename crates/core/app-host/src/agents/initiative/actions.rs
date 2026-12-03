//! Remote action dispatch, `TurnProvider` adapter, and look-round controls for a person's
//! initiative.

use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use tilo_action_services::workspace_events::{self, EventView, Events};
use tilo_actions::remote::person_initiative::{self, Look, LookEnded, LookRound, Settings, TurnOn};
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, CatalogueProvider, CatalogueQuery, InvocationReceipt,
    InvokeArgument, InvokeRequest, Pending, ReceiptStatus, RemoteActionMessage, RemoteActionTarget,
    pending,
};
use tilo_actions::{ActionOutput, InvocationUpdate};
use tilo_automation::{Schedule, TriggerSpec};
use tilo_server_protocol::WorkspaceId;

use super::catalogue::rows;
use super::store::{Kept, LOOK_NOW_INSTALLATION, Owner};
use super::{Asker, Initiative, NAME, PURPOSE, TOLD, look, look_round_spender};
use crate::agents::events::Asker as EventsAsker;
use crate::agents::turn_provider::{Ending, Rows, TurnProvider};

#[must_use]
pub fn addresses(message: &RemoteActionMessage) -> bool {
    match message {
        RemoteActionMessage::CatalogueRequest { query, .. } => {
            query.provider.as_deref() == Some(person_initiative::PROVIDER)
        }
        RemoteActionMessage::Invoke(r) => r.target.provider == person_initiative::PROVIDER,
        _ => false,
    }
}

pub(super) struct Asked<'a> {
    pub(super) workspace_id: WorkspaceId,
    pub(super) caller: &'a Caller,
    pub(super) owner: Owner,
    pub(super) person: [u8; 32],
    pub(super) asker: Asker,
}

impl Asked<'_> {
    pub(super) fn only(&self, asker: Asker, why: &str) -> Result<(), ActionCallError> {
        if self.asker == asker {
            Ok(())
        } else {
            Err(refused(why.to_owned()))
        }
    }

    pub(super) fn events_asker(&self) -> EventsAsker {
        let person = hex::encode(self.person);
        let agent = self
            .caller
            .acting()
            .member_id()
            .filter(|m| m.is_agent())
            .cloned();
        EventsAsker { person, agent }
    }
}

/// Turn-scoped [`TurnProvider`] exposing `tilo.initiative` actions inside hosted agent turns.
#[derive(Clone)]
pub struct TurnInitiative {
    initiative: Arc<Initiative>,
    workspace: String,
    workspace_id: WorkspaceId,
}

impl TurnInitiative {
    #[must_use]
    pub fn new(
        initiative: Arc<Initiative>,
        workspace: impl Into<String>,
        workspace_id: WorkspaceId,
    ) -> Self {
        Self {
            initiative,
            workspace: workspace.into(),
            workspace_id,
        }
    }
}

impl TurnProvider for TurnInitiative {
    fn providers(&self, caller: &Caller) -> Vec<CatalogueProvider> {
        self.initiative
            .provider(self.workspace_id, caller)
            .into_iter()
            .collect()
    }

    fn rows(&self, caller: &Caller, query: &CatalogueQuery) -> Option<Rows> {
        if query.provider.as_deref() != Some(person_initiative::PROVIDER) {
            return None;
        }
        let rows = Initiative::asker(self.workspace_id, caller)
            .map(rows)
            .unwrap_or_default();
        Some(Pending::ready(Ok(rows)))
    }

    fn takes(&self, target: &RemoteActionTarget) -> bool {
        target.provider == person_initiative::PROVIDER
    }

    fn invoke(self: Arc<Self>, caller: Caller, request: InvokeRequest) -> Ending {
        let init = Arc::clone(&self.initiative);
        let workspace_id = self.workspace_id;
        let _workspace = self.workspace.clone();
        Box::pin(async move {
            let receipt = init
                .invoking(workspace_id, &caller, request)
                .await
                .ok_or_else(|| unavailable("initiative action did not complete".into()))?;
            match receipt.status {
                ReceiptStatus::Completed { output } => Ok(InvocationUpdate::Succeeded {
                    invocation: receipt.invocation,
                    output,
                }),
                ReceiptStatus::Failed { error } => Ok(InvocationUpdate::Failed {
                    invocation: receipt.invocation,
                    error,
                }),
                ReceiptStatus::Rejected { error } => Err(error),
                ReceiptStatus::Cancelled { message } => Ok(InvocationUpdate::Cancelled {
                    invocation: receipt.invocation,
                    message,
                }),
                ReceiptStatus::Accepted => Err(unavailable(
                    "initiative action did not finish immediately".into(),
                )),
            }
        })
    }
}

impl Initiative {
    #[must_use]
    pub fn serve(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        match message {
            RemoteActionMessage::CatalogueRequest { correlation, query } => {
                Some(Pending::ready(RemoteActionMessage::CatalogueResponse {
                    correlation,
                    result: Ok(self.catalogue(workspace_id, caller, &query)),
                }))
            }
            RemoteActionMessage::Invoke(req) => Some(
                self.invoking(workspace_id, caller, req)
                    .map(RemoteActionMessage::Receipt),
            ),
            _ => None,
        }
    }

    #[must_use]
    #[allow(
        clippy::unused_self,
        reason = "keeps method receiver consistent with Initiative service API"
    )]
    pub fn catalogue(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        query: &CatalogueQuery,
    ) -> CataloguePage {
        let rows = Self::asker(workspace_id, caller)
            .map(rows)
            .unwrap_or_default();
        let mut page = CataloguePage::from_rows(String::from("0"), rows, query);
        if query.provider.is_none() {
            page.providers = self.provider(workspace_id, caller).into_iter().collect();
        }
        page
    }

    #[must_use]
    #[allow(
        clippy::unused_self,
        reason = "keeps method receiver consistent with Initiative service API"
    )]
    pub fn provider(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
    ) -> Option<CatalogueProvider> {
        Self::asker(workspace_id, caller).map(|_| CatalogueProvider {
            provider: person_initiative::PROVIDER.to_owned(),
            app_id: person_initiative::PROVIDER.to_owned(),
            workspace: workspace_id.to_string(),
            document_id: String::new(),
            browsable: true,
            live: false,
        })
    }

    pub(super) fn asker(workspace_id: WorkspaceId, caller: &Caller) -> Option<Asker> {
        Self::asked(workspace_id, caller).ok().map(|a| a.asker)
    }

    #[must_use]
    pub fn invoking(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<InvocationReceipt> {
        let inv = request.invocation;
        // Asked on whatever thread its caller answers on, which may drive no runtime.
        let runtime = match tilo_rt::asked_runtime() {
            Ok(runtime) => runtime,
            Err(error) => return Pending::ready(receipt(inv, Err(unavailable(error.to_string())))),
        };
        let (completer, answered) = pending();
        let (init, caller) = (self.clone(), caller.clone());
        runtime.spawn(async move {
            let ans = if request.target.address.resource == person_initiative::PROPOSALS {
                init.proposing(workspace_id, &caller, &request).await
            } else if request.target.address.resource == person_initiative::LOOK_ROUND
                && request.target.address.action == person_initiative::LOOK_NOW
            {
                init.look_now_action(workspace_id, &caller).await
            } else {
                init.answer(workspace_id, &caller, &request).await
            };
            completer.complete(receipt(inv, ans));
        });
        answered
    }

    async fn look_now_action(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
    ) -> Result<Value, ActionCallError> {
        let asked = Self::asked(workspace_id, caller)?;
        asked.only(
            Asker::Person,
            "only the person themselves asks for tasks right now",
        )?;
        said(&self.look_now(&asked).await?)
    }

    pub(super) fn asked(
        workspace_id: WorkspaceId,
        caller: &Caller,
    ) -> Result<Asked<'_>, ActionCallError> {
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        let events_asker = EventsAsker::of(&actor).ok_or_else(|| {
            refused("initiative is a person's, or their assistant's, to use".into())
        })?;
        let person: [u8; 32] = hex::decode(&events_asker.person)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| refused("caller names no known person".into()))?;
        let asker = if events_asker.agent.is_some() {
            Asker::Assistant
        } else {
            Asker::Person
        };
        Ok(Asked {
            workspace_id,
            caller,
            owner: (workspace_id.to_string(), events_asker.person),
            person,
            asker,
        })
    }

    async fn answer(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let asked = Self::asked(workspace_id, caller)?;
        if request.target.address.resource != person_initiative::LOOK_ROUND {
            return Err(ActionCallError::UnknownAction);
        }
        match request.target.address.action.as_str() {
            person_initiative::READ => {}
            person_initiative::TURN_ON => {
                let wanted: TurnOn = argument(request, "turning it on names a rhythm or a limit")?;
                self.turn_on(&asked, &wanted).await?;
            }
            person_initiative::TURN_OFF => self.turn_off(&asked).await?,
            person_initiative::CHANGE => {
                let wanted: Settings = argument(request, "a change names a rhythm or a limit")?;
                self.set(&asked, &wanted).await?;
            }
            _ => return Err(ActionCallError::UnknownAction),
        }
        said(&self.look_round(&asked).await?)
    }

    pub(super) async fn of_events(
        &self,
        asked: &Asked<'_>,
        action: &str,
        arguments: &Value,
    ) -> Result<Value, ActionCallError> {
        let events = self
            .inner
            .events
            .get()
            .ok_or_else(|| unavailable("this server has started no events yet".into()))?;
        let ev_asker = asked.events_asker();
        events
            .answer(&asked.owner.0, &ev_asker, action, arguments.clone())
            .await
            .map_err(|failure| {
                if failure.retryable {
                    unavailable(failure.message)
                } else {
                    refused(failure.message)
                }
            })
    }

    async fn event(
        &self,
        asked: &Asked<'_>,
        kept: &Kept,
    ) -> Result<Option<EventView>, ActionCallError> {
        let Some(id) = &kept.event else {
            return Ok(None);
        };
        if self.inner.events.get().is_none() {
            return Ok(None);
        }
        let events: Events = heard(
            self.of_events(asked, workspace_events::LIST, &json!({}))
                .await?,
        )?;
        Ok(events.events.into_iter().find(|e| &e.id == id))
    }

    fn limit(
        asked: &Asked<'_>,
        kept: &Kept,
        wanted: Option<u64>,
    ) -> Result<Option<u64>, ActionCallError> {
        if let Some(lim) = wanted
            && asked.asker != Asker::Person
            && lim > kept.day_limit()
        {
            return Err(refused(
                "only the person themselves raises what looking round may spend in a day".into(),
            ));
        }
        Ok(wanted)
    }

    async fn turn_on(&self, asked: &Asked<'_>, wanted: &TurnOn) -> Result<(), ActionCallError> {
        let kept = self.kept(&asked.owner);
        let limit = Self::limit(asked, &kept, wanted.day_limit_micros)?;
        let when = wanted.when.as_deref().map(rhythm).transpose()?;
        let event = if let Some(ev) = self.event(asked, &kept).await? {
            if let Some(w) = when.filter(|w| *w != ev.when) {
                self.of_events(
                    asked,
                    workspace_events::CHANGE,
                    &json!({"event": ev.id, "when": w}),
                )
                .await?;
            }
            if !ev.on {
                self.of_events(asked, workspace_events::RESUME, &json!({"event": ev.id}))
                    .await?;
            }
            ev.id
        } else {
            let made: EventView = heard(
                self.of_events(
                    asked,
                    workspace_events::SET_UP,
                    &json!({
                        "name": NAME,
                        "when": when.unwrap_or_else(|| person_initiative::DEFAULT_WHEN.to_owned()),
                        "instruction": TOLD,
                        "purpose": PURPOSE,
                    }),
                )
                .await?,
            )?;
            made.id
        };
        self.change(&asked.owner, |k| {
            if k.event.as_deref() != Some(event.as_str()) {
                k.seen = look::Seen::default();
            }
            k.event = Some(event);
            if limit.is_some() {
                k.day_limit_micros = limit;
            }
        })
        .map_err(unavailable)
    }

    async fn turn_off(&self, asked: &Asked<'_>) -> Result<(), ActionCallError> {
        let kept = self.kept(&asked.owner);
        if let Some(ev) = self.event(asked, &kept).await?.filter(|e| e.on) {
            self.of_events(asked, workspace_events::PAUSE, &json!({"event": ev.id}))
                .await?;
        }
        Ok(())
    }

    async fn set(&self, asked: &Asked<'_>, wanted: &Settings) -> Result<(), ActionCallError> {
        let kept = self.kept(&asked.owner);
        let limit = Self::limit(asked, &kept, wanted.day_limit_micros)?;
        if let Some(when) = wanted.when.as_deref().map(rhythm).transpose()? {
            let ev = self.event(asked, &kept).await?.ok_or_else(|| {
                refused("it has no rhythm to change before it was turned on".into())
            })?;
            self.of_events(
                asked,
                workspace_events::CHANGE,
                &json!({"event": ev.id, "when": when}),
            )
            .await?;
        }
        if limit.is_some() {
            self.change(&asked.owner, |k| k.day_limit_micros = limit)
                .map_err(unavailable)?;
        }
        Ok(())
    }

    pub(super) async fn look_round(&self, asked: &Asked<'_>) -> Result<LookRound, ActionCallError> {
        let kept = self.kept(&asked.owner);
        let event = self.event(asked, &kept).await?;
        let (day, limit) = (crate::agents::today(), kept.day_limit());
        let (sid, sname) = event.as_ref().map_or((LOOK_NOW_INSTALLATION, NAME), |e| {
            (e.id.as_str(), e.name.as_str())
        });
        let spent = self.spent(
            &asked.person,
            &look_round_spender(&asked.owner.0, sid, sname, &day, limit),
        );
        let mut looks: Vec<Look> = kept.looks.iter().rev().map(|k| k.look.clone()).collect();
        if let (Some(newest), Some(first)) = (kept.looks.back(), looks.first_mut())
            && newest.look.ended == LookEnded::Told
            && newest.day == day
        {
            first.cost_micros = spent.saturating_sub(newest.spent_before_micros);
        }
        Ok(LookRound {
            on: event.as_ref().is_some_and(|e| e.on),
            when: event.as_ref().map_or_else(
                || person_initiative::DEFAULT_WHEN.to_owned(),
                |e| e.when.clone(),
            ),
            next_at_ms: event.as_ref().and_then(|e| e.next_at_ms),
            event: event.map(|e| e.id),
            day_limit_micros: limit,
            spent_today_micros: spent,
            day,
            looks,
        })
    }
}

pub(super) fn rhythm(when: &str) -> Result<String, ActionCallError> {
    let trigger = tilo_automation::trigger_line::trigger_of_line(when).map_err(refused)?;
    match &trigger {
        TriggerSpec::Schedule {
            schedule: Schedule::Interval { seconds },
            ..
        } if *seconds < person_initiative::MIN_PERIOD_SECS => Err(refused(format!(
            "it looks round every {} seconds at the most often",
            person_initiative::MIN_PERIOD_SECS
        ))),
        TriggerSpec::Schedule { .. } => Ok(tilo_automation::trigger_line::trigger_line(&trigger)),
        _ => Err(refused(
            "a look-round has a rhythm: `every 1800 seconds`, `every day at 09:00`".into(),
        )),
    }
}

fn receipt(
    invocation: tilo_actions::InvocationId,
    answer: Result<Value, ActionCallError>,
) -> InvocationReceipt {
    let status = match answer {
        Ok(v) => ReceiptStatus::Completed {
            output: ActionOutput {
                value: Some(v),
                resources: Vec::new(),
            },
        },
        Err(error) => ReceiptStatus::Rejected { error },
    };
    InvocationReceipt { invocation, status }
}

pub(super) fn refused(reason: String) -> ActionCallError {
    ActionCallError::Refused { reason }
}

pub(super) fn unavailable(reason: String) -> ActionCallError {
    ActionCallError::Unavailable { reason }
}

pub(super) fn argument<T: serde::de::DeserializeOwned>(
    request: &InvokeRequest,
    what: &str,
) -> Result<T, ActionCallError> {
    let bad = || ActionCallError::InvalidRequest {
        reason: what.to_owned(),
    };
    let InvokeArgument::Json(arg) = &request.argument else {
        return Err(bad());
    };
    serde_json::from_value(Value::Object(arg.clone())).map_err(|_| bad())
}

pub(super) fn said<T: Serialize>(answer: &T) -> Result<Value, ActionCallError> {
    serde_json::to_value(answer).map_err(|e| refused(e.to_string()))
}

pub(super) fn heard<T: serde::de::DeserializeOwned>(answer: Value) -> Result<T, ActionCallError> {
    serde_json::from_value(answer).map_err(|e| unavailable(e.to_string()))
}
