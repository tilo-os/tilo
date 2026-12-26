//! One owner-reviewed, tool-free assessment on the person's actual assistant
//! model. The initiative provider admits the owner and binds the evidence.
//! Neither the agent's conversation nor its instructions are read here.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use tilo_actions::remote::person_device_context::{AnalysisDayLimit, AnalysisHold};
use tilo_actions::remote::{ActionCallError, person_initiative as pi};
use tilo_agent_session::transform::{self, Interaction, TransformModel};
use tilo_clock::time::Duration;
use tilo_image_codec::{AdmissionLimits, Format};
use tilo_member_types::Actor;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::{
    Content, ErrorKind, Message, ModelRequest, Role, StopReason, ToolChoice,
};
use tilo_person_services::model_answers::{ModelAnswerer, ModelRefusal, Spender};
use tilo_person_services::model_answers::{ModelDescriptor, ProfileLimits};
use tilo_person_services::person_device_context::ReviewDispatch;
use tilo_person_services::person_device_context::analysis::AnalysisInput;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_agent::Agent;
use tilo_workspace_service::workspaces::Workspaces;

use super::{Running, record_cost};
use crate::agents::{discovery, spending_day, today};

const UNAVAILABLE: &str = "The assistant's selected model is unavailable for private assessments.";
const CANCELLED: &str = "The assessment was cancelled.";
const INVALID: &str = "The model did not return a valid assessment.";
const NO_VISION: &str =
    "The selected model cannot read images. Remove the image or choose a model with vision.";
const BAD_IMAGE: &str = "Review the image again. It must be a valid JPEG within the image limits.";
const IMAGE_LIMITS: AdmissionLimits = AdmissionLimits {
    max_encoded_bytes: 192 * 1024,
    max_dimension: 1280,
    max_rgba_bytes: 1280 * 1280 * 4,
};

fn refused(reason: &str) -> ActionCallError {
    ActionCallError::Refused {
        reason: reason.to_owned(),
    }
}

// Provider diagnostics can quote arbitrary parts of the input or response.
fn refusal(error: &ModelRefusal) -> &'static str {
    match error {
        ModelRefusal::CannotTake {
            what: tilo_person_services::model_answers::Input::Picture,
            ..
        } => NO_VISION,
        ModelRefusal::DayLimitReached { .. } | ModelRefusal::InsufficientBudget { .. } => {
            "The assistant has too little budget left for this assessment."
        }
        ModelRefusal::SpendUnreadable => "The assistant's spending limit could not be checked.",
        ModelRefusal::WorkspaceRefuses { .. } | ModelRefusal::AddressRefused { .. } => {
            "The workspace does not allow this model destination."
        }
        ModelRefusal::Provider(error) if error.kind == ErrorKind::Cancelled => CANCELLED,
        ModelRefusal::Provider(error) if error.kind == ErrorKind::TimedOut => {
            "The assessment timed out."
        }
        ModelRefusal::Provider(error) if error.kind == ErrorKind::Refused => {
            "The model declined the assessment."
        }
        _ => UNAVAILABLE,
    }
}

struct Selected {
    profile_limits: Option<ProfileLimits>,
    descriptor: ModelDescriptor,
    options: pi::SnapshotOptions,
    model: ModelAnswerer,
    agent: Agent,
    spender: Spender,
}

fn label(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.len() <= 256
        && !text.contains("://")
        && !text.contains(['?', '#', '@'])
        && !text.chars().any(|c| c.is_control() || matches!(
            c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )))
    .then_some(text)
}

async fn selected(
    workspaces: &Workspaces,
    workspace: WorkspaceId,
    person: &[u8; 32],
    check_budget: bool,
) -> Result<Selected, ActionCallError> {
    let id = workspace.to_string();
    let roster = discovery::active_agents(workspaces, &id)
        .await
        .map_err(|_| refused(UNAVAILABLE))?;
    let agent = discovery::primary_assistants(&roster)
        .remove(person)
        .ok_or_else(|| refused("Choose an active assistant in this workspace."))?;
    let (spender, prior) = spending_day(&id, &agent, &today());
    // Match the main assistant's Task selection, even though freeform
    // transforms normally run as OneShot. A missing named choice must fail.
    let answerer = PersonServices::of(workspaces)
        .workspace_model(workspace, Interaction::Task)
        .naming(agent.model.as_deref())
        .spending_after(spender.clone(), prior)
        .json_object(true);
    let (model, review) = tokio::task::spawn_blocking(move || {
        if check_budget {
            answerer.within_day()?;
        }
        answerer.reviewed()
    })
    .await
    .map_err(|_| refused(UNAVAILABLE))?
    .map_err(|error| refused(refusal(&error)))?;
    let name = label(review.model.display_label())
        .or_else(|| label(&review.model.id))
        .filter(|_| review.destination.len() <= 320)
        .ok_or_else(|| refused(UNAVAILABLE))?;
    // The approval binds the owner and assistant generation as well as
    // the full provider configuration. It conveys no permission to call.
    let identity = serde_json::to_vec(&(
        id,
        person,
        &agent.id.0,
        agent.created_at,
        &agent.model,
        agent.spend_limit_micros,
    ))
    .map_err(|_| refused(UNAVAILABLE))?;
    let mut digest = blake3::Hasher::new_derive_key("tilo.initiative private assessment v1");
    digest.update(&identity);
    digest.update(review.binding.as_bytes());
    Ok(Selected {
        profile_limits: review.profile_limits,
        options: pi::SnapshotOptions {
            route: digest.finalize().to_hex().to_string(),
            model: name.to_owned(),
            destination: review.destination,
            vision: review.model.vision,
        },
        descriptor: review.model,
        model,
        agent,
        spender,
    })
}

/// The same private selection as a reviewed snapshot. Only the execution
/// path holds an answerer. Route disclosure is passive.
pub(in crate::agents) struct BriefingModel {
    pub profile_limits: Option<ProfileLimits>,
    pub options: pi::SnapshotOptions,
    pub descriptor: ModelDescriptor,
    pub limit: AnalysisDayLimit,
    selected: Selected,
}

pub(in crate::agents) async fn briefing_model(
    workspaces: &Workspaces,
    workspace: &str,
    person: &[u8; 32],
    assistant: &str,
    check_budget: bool,
) -> Result<BriefingModel, AnalysisHold> {
    let id = WorkspaceId::parse(workspace).ok_or(AnalysisHold::Changed)?;
    let selected = selected(workspaces, id, person, false)
        .await
        .map_err(|_| AnalysisHold::Unavailable)?;
    if selected.agent.id.0 != assistant {
        return Err(AnalysisHold::Changed);
    }
    let limit = AnalysisDayLimit::from_setting(selected.spender.limit_micros)?;
    if check_budget {
        if tilo_model_gateway::pricing::listed_price_of(&selected.descriptor.id).is_none() {
            return Err(AnalysisHold::Budget);
        }
        let model = selected.model.clone();
        tokio::task::spawn_blocking(move || model.within_day())
            .await
            .map_err(|_| AnalysisHold::Unavailable)?
            .map_err(|_| AnalysisHold::Budget)?;
    }
    Ok(BriefingModel {
        profile_limits: selected.profile_limits,
        options: selected.options.clone(),
        descriptor: selected.descriptor.clone(),
        limit,
        selected,
    })
}

impl BriefingModel {
    /// Only release the pinned answerer with the matching one-call claim.
    /// Keep the spending day and prior that were bound to this answerer.
    pub(in crate::agents) async fn update_answerer(
        self,
        services: &PersonServices,
        update: &ReviewDispatch,
    ) -> Option<(ModelAnswerer, Spender, u64)> {
        update
            .matches_update_route(services, &self.options.route)
            .await
            .then(|| {
                let Selected {
                    model,
                    agent,
                    spender,
                    ..
                } = self.selected;
                let prior = agent.spent_on(&spender.day);
                (
                    model.for_scheduled_review(Some(update.clone())),
                    spender,
                    prior,
                )
            })
    }

    pub(in crate::agents) async fn available(&self) -> Result<Option<u64>, AnalysisHold> {
        let model = self.selected.model.clone();
        let payer = self.selected.spender.clone();
        let prior = self.selected.agent.spent_on(&payer.day);
        tokio::task::spawn_blocking(move || {
            crate::agents::device_context::remaining_budget(&model, &payer, prior)
        })
        .await
        .map_err(|_| AnalysisHold::Unavailable)?
    }

    pub(in crate::agents) async fn check_reserve(
        &self,
        calls: Vec<(u64, u32)>,
    ) -> Result<(), AnalysisHold> {
        let model = self.selected.model.clone();
        tokio::task::spawn_blocking(move || model.check_analysis_reserve(&calls))
            .await
            .map_err(|_| AnalysisHold::Unavailable)?
    }

    pub(in crate::agents) async fn ask(
        self,
        workspaces: &Workspaces,
        input: &AnalysisInput,
        stage: u8,
        instructions: String,
        evidence: String,
        limits: (u32, Duration),
    ) -> Result<String, AnalysisHold> {
        let Selected {
            model,
            agent,
            spender,
            ..
        } = self.selected;
        let (tokens, timeout) = limits;
        // The verified profile route already bounds the entire serialized
        // answer at the gateway. A raw-input limit cannot bound decoded JSON.
        let max_bytes = self
            .profile_limits
            .is_none()
            .then_some(crate::agents::device_context::MAX_DISTILL_INPUT_BYTES);
        // The normal answerer prices and reserves the actual assembled request
        // before consuming its single handoff, then reconciles provider usage.
        let model = model.for_analysis_once(input, stage);
        let store = workspaces.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let mut cancel = CancelOnDrop(Some(Arc::clone(&stopped)));
        let result = tokio::task::spawn_blocking(move || {
            if spender.day != today() {
                return Err(AnalysisHold::Changed);
            }
            let asked = Reviewed {
                model,
                jpeg: None,
                max_bytes,
                stop: &stopped,
                cost: AtomicU64::new(0),
            };
            let result = asked.answer(Interaction::Task, &instructions, &evidence, tokens, timeout);
            let cost = asked.cost.load(Ordering::Relaxed);
            if cost > 0 {
                // Never log a workspace, identity, request or raw failure for this call.
                tokio::runtime::Handle::current()
                    .block_on(crate::agents::count_spend(
                        &store,
                        &spender.workspace,
                        &agent,
                        &spender.day,
                        cost,
                    ))
                    .map_err(|_| AnalysisHold::Budget)?;
            }
            result.map_err(|_| {
                asked
                    .model
                    .analysis_refusal()
                    .unwrap_or(AnalysisHold::Incomplete)
            })
        })
        .await
        .map_err(|_| AnalysisHold::Unavailable)?;
        cancel.0 = None;
        result
    }
}

pub(in crate::agents) async fn snapshot_options(
    workspaces: &Workspaces,
    workspace: WorkspaceId,
    person: &[u8; 32],
) -> Result<pi::SnapshotOptions, ActionCallError> {
    Ok(selected(workspaces, workspace, person, true).await?.options)
}

/// Header admission precedes decoding. Check the pixels too, so a truncated
/// JPEG or a forged size cannot become evidence of seeing the reviewed region.
fn valid_image(image: &pi::SnapshotImage) -> bool {
    let (width, height) = (image.width, image.height);
    let (cw, ch) = (image.crop_width, image.crop_height);
    if image.jpeg.len() > 256 * 1024
        || width > cw
        || height > ch
        || IMAGE_LIMITS.rgba_len(width, height).is_err()
        || image
            .x
            .checked_add(cw)
            .is_none_or(|x| x > image.original_width)
        || image
            .y
            .checked_add(ch)
            .is_none_or(|y| y > image.original_height)
    {
        return false;
    }
    // A fitted crop can differ from the exact ratio by a rounded pixel.
    let scaled = |a: u32, b: u32| u64::from(a).saturating_mul(u64::from(b));
    if scaled(width, ch).abs_diff(scaled(height, cw)) > u64::from(cw.max(ch)) {
        return false;
    }
    let Ok(bytes) = STANDARD.decode(&image.jpeg) else {
        return false;
    };
    bytes.ends_with(&[0xff, 0xd9])
        && tilo_image_codec::sniff(&bytes) == Some(Format::Jpeg)
        && IMAGE_LIMITS.admit(&bytes) == Ok((width, height))
        && tilo_image_codec::decode_now(&bytes, None).is_ok_and(|decoded| {
            (decoded.width, decoded.height) == (width, height)
                && IMAGE_LIMITS.validate(&decoded).is_ok()
        })
}

struct Reviewed<'a> {
    model: ModelAnswerer,
    jpeg: Option<&'a str>,
    max_bytes: Option<usize>,
    stop: &'a AtomicBool,
    cost: AtomicU64,
}

impl TransformModel for Reviewed<'_> {
    fn may_echo_rejections(&self) -> bool {
        false
    }

    fn answer(
        &self,
        _kind: Interaction,
        instructions: &str,
        input: &str,
        max_output_tokens: u32,
        timeout: Duration,
    ) -> Result<String, String> {
        let mut user = Message::text(Role::User, input);
        if let Some(jpeg) = self.jpeg {
            user.content.push(Content::Image {
                media_type: Format::Jpeg.mime().to_owned(),
                base64: jpeg.to_owned(),
            });
        }
        let request = ModelRequest {
            messages: vec![Message::text(Role::System, instructions), user],
            tools: Vec::new(),
            tool_choice: ToolChoice::None,
            max_output_tokens,
        };
        let now = tilo_clock::now();
        let said = self
            .model
            .answer_blocking(
                &request,
                now.checked_add(timeout).unwrap_or(now),
                &|| self.stop.load(Ordering::Acquire),
                &mut |_| {},
            )
            .map_err(|error| refusal(&error).to_owned())?;
        self.cost
            .store(said.response.cost_micros, Ordering::Relaxed);
        if said.response.stop_reason != StopReason::EndTurn
            || said.response.message.role != Role::Assistant
            || said
                .response
                .message
                .content
                .iter()
                .any(|part| !matches!(part, Content::Text { .. } | Content::Reasoning { .. }))
        {
            return Err(INVALID.to_owned());
        }
        let text = said.text();
        if self.max_bytes.is_some_and(|max| text.len() > max) {
            return Err(INVALID.to_owned());
        }
        Ok(text)
    }
}

// A cancelled action can also drop its future while a blocking transform
// is still running. Signal the transport in that case as well.
struct CancelOnDrop(Option<Arc<AtomicBool>>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(stop) = &self.0 {
            stop.store(true, Ordering::Release);
        }
    }
}

pub(in crate::agents) async fn assess_snapshot(
    workspaces: &Workspaces,
    workspace: WorkspaceId,
    person: &[u8; 32],
    route: &str,
    call: transform::Call,
    image: Option<&pi::SnapshotImage>,
    stop: Arc<AtomicBool>,
) -> Result<Value, ActionCallError> {
    static RUNNING: LazyLock<Running<(WorkspaceId, Actor)>> = LazyLock::new(Running::default);
    if stop.load(Ordering::Acquire) {
        return Err(refused(CANCELLED));
    }
    let Selected {
        options,
        model,
        agent,
        spender,
        ..
    } = selected(workspaces, workspace, person, true).await?;
    if options.route != route {
        return Err(refused(pi::SNAPSHOT_ROUTE_CHANGED));
    }
    if image.is_some() && !options.vision {
        return Err(refused(NO_VISION));
    }
    let place = RUNNING
        .begin(&(workspace, Actor::from(agent.member())))
        .ok_or_else(|| refused("The assistant is busy. Try again shortly."))?;
    let image = image.cloned();
    let store = workspaces.clone();
    let mut cancellation = CancelOnDrop(Some(Arc::clone(&stop)));
    let stopped = Arc::clone(&stop);
    let result = tokio::task::spawn_blocking(move || {
        let _place = place;
        if image.as_ref().is_some_and(|image| !valid_image(image)) {
            return Err(refused(BAD_IMAGE));
        }
        let asked = Reviewed {
            model,
            max_bytes: Some(32 * 1024),
            jpeg: image.as_ref().map(|image| image.jpeg.as_str()),
            stop: &stopped,
            cost: AtomicU64::new(0),
        };
        let result = transform::run_until(&call, &asked, &stopped);
        record_cost(
            &tokio::runtime::Handle::current(),
            &store,
            &agent,
            &spender,
            asked.cost.load(Ordering::Relaxed),
        );
        result
            .map_err(|failure| {
                if failure.code == transform::code::MODEL_UNAVAILABLE {
                    // Reviewed::answer only returns fixed, content-free messages.
                    refused(&failure.message)
                } else {
                    refused(INVALID)
                }
            })?
            .value
            .ok_or_else(|| refused(INVALID))
    })
    .await
    .map_err(|_| refused(UNAVAILABLE))?;
    cancellation.0 = None;
    if stop.load(Ordering::Acquire) {
        return Err(refused(CANCELLED));
    }
    let value = result?;
    // This very call may have used the last of the day's allowance.
    // Recheck the selection, without charging or requiring another call.
    if selected(workspaces, workspace, person, false)
        .await?
        .options
        .route
        != route
    {
        return Err(refused(pi::SNAPSHOT_ROUTE_CHANGED));
    }
    if stop.load(Ordering::Acquire) {
        return Err(refused(CANCELLED));
    }
    Ok(value)
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod tests;
