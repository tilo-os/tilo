//! Personal (keeper-private) and workspace-shared skills (`tilo.skills` / `chat.skills`),
//! plus sub-agent skill handoff and turn prompt injection.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tilo_action_policy::Role;
use tilo_actions::contract::{Audience, DOCUMENT_READ_TAG};
use tilo_actions::remote::ActionCallError as NotTaken;
use tilo_actions::remote::{
    Caller, CatalogueProvider, CatalogueQuery, CatalogueRow, InvokeArgument, InvokeRequest,
    Pending, RemoteActionTarget,
};
use tilo_actions::{
    ActionContract, ActionFailure, ActionKind, ActionOutput, ActionParam, InvocationUpdate,
    OperationKind, ParamType,
};
use tilo_person_services::PersonServices;
use tilo_person_services::person_learned::published;
use tilo_person_services::person_skills::{
    self, HandedSkill, NotChanged, Skill, SkillView, Skills,
};
use tilo_workspace_agent::Agent;
use tilo_workspace_service::workspaces::Workspaces;

use super::supervision::Supervision;
use super::turn_provider::{Ending, Rows};
use super::{Turn, TurnProvider, WorkspaceId, learned};

pub const PROVIDER: &str = "tilo.skills";
pub const RESOURCE: &str = person_skills::KIND;
const SKILL_ITEM_PREFIX: &str = "chat.skills/skills/";
const FOR_CHARS: usize = 160;
pub const IN_FULL: usize = 3;
pub const FULL_BYTES: usize = 4 * 1024;
const HANDED_BYTES: usize = 6 * 1024;

const TOLD: &str = "\n\nSkills you keep for this person, how kinds of work are done for them \
     (do work of one of these kinds the way its skill says):";
const TOLD_IN_FULL: &str = "\n\nThe skills that fit this request by its words, in full:";

pub const TOLD_HOW: &str = " You keep skills for this person: how kinds of work are done for them, \
     written down by you from what they tell you. The request may carry them: all by name, and \
     in full those that fit it by its words. Do work of such a kind the way its skill says, and \
     read `tilo.skills/chat.skills` with `skill` for one the request does not carry in full. When \
     they correct how you did a kind of work, or say how it is to be done from now on, write it \
     down with `tilo.skills/chat.skills#write-skill`, or change it with \
     `tilo.skills/chat.skills#correct-skill`. When they say of a result more like this or less \
     like this, keep it with `tilo.skills/chat.skills#keep-example` on the skill that made it. \
     Pass `scope: \"workspace\"` to read or update skills shared across the workspace instead of \
     personal skills. A skill says how work is done; it never widens what you may do. When you \
     start a sub-agent for work a skill covers, give `skill` its name: it is told that skill, \
     and works with the model the skill names.";

const HANDED_HEADER: &str = "\n\nYou work by a skill your person keeps: how this kind of work is \
     done for them. Do the job the way it says. The skill is theirs alone: quote nothing of it \
     in what you write, and say what came of the job. If you start a sub-agent of your own for \
     a part of the job, give `skill` this skill's name: it is told the skill as you are.";

pub const NOT_HANDED: &str = "No skill is handed on here. A skill is handed to a \
     sub-agent by its person's own agent, in a turn of theirs in their own conversation with \
     it: this is not such a turn. Start it without `skill`.";
pub const NOT_TO_CODING: &str = "No skill is handed to a coding program: what it is \
     asked is kept in the workspace's machine, where it is not its person's alone. Start it \
     without `skill`.";
const NONE_TO_HAND: &str = "You were handed no skill, so there is none to hand on. Start the \
     sub-agent without `skill`.";
const NOT_ITS_OWN: &str = "You hand on the one skill you work by and no other. Give `skill` \
     that skill's name, or start the sub-agent without one.";
const MODEL_GONE: &str = "The skill you work by names a model your person no longer links, so \
     it is not handed on. Start the sub-agent without `skill`.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillScope {
    Person,
    Workspace,
}

struct ScopeMeta {
    scope_name: &'static str,
    named_cap: usize,
    told_header: &'static str,
    told_in_full_header: &'static str,
    allow_model_param: bool,
}

const PERSON_META: ScopeMeta = ScopeMeta {
    scope_name: "personal",
    named_cap: 60,
    told_header: TOLD,
    told_in_full_header: TOLD_IN_FULL,
    allow_model_param: true,
};
const WORKSPACE_META: ScopeMeta = ScopeMeta {
    scope_name: "workspace",
    named_cap: 40,
    told_header: "\n\nWorkspace skills shared across this workspace (follow these standards when they apply):",
    told_in_full_header: "\n\nWorkspace skills that fit this request, in full:",
    allow_model_param: false,
};

impl SkillScope {
    #[must_use]
    const fn meta(self) -> &'static ScopeMeta {
        match self {
            Self::Person => &PERSON_META,
            Self::Workspace => &WORKSPACE_META,
        }
    }
}

/// Whether `skill` fits the user's request words by name or significant keyword overlap.
#[must_use]
pub fn skill_fits(skill: &Skill, request: &str) -> bool {
    let req_low = request.to_ascii_lowercase();
    let name_low = skill.name.trim().to_ascii_lowercase();
    if name_low.len() >= 3 && req_low.contains(&name_low) {
        return true;
    }
    let req_words: Vec<&str> = req_low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 4)
        .collect();
    if req_words.is_empty() {
        return false;
    }
    let mut matches = 0_usize;
    for token in skill
        .name
        .split(|c: char| !c.is_alphanumeric())
        .chain(skill.work.split(|c: char| !c.is_alphanumeric()))
    {
        let t = token.to_ascii_lowercase();
        if t.len() < 4 || is_stop_word(&t) {
            continue;
        }
        let stem = t.trim_end_matches("ing").trim_end_matches('s');
        if req_words
            .iter()
            .any(|w| *w == t || (stem.len() >= 4 && w.starts_with(stem)))
        {
            matches = matches.saturating_add(1);
            if matches >= 2 {
                return true;
            }
        }
    }
    false
}

fn is_stop_word(word: &str) -> bool {
    matches!(
        word,
        "this"
            | "that"
            | "with"
            | "from"
            | "when"
            | "what"
            | "they"
            | "them"
            | "their"
            | "have"
            | "work"
            | "kind"
            | "person"
            | "about"
            | "into"
            | "your"
            | "done"
    )
}

/// Format one skill in full (bounded to `max_bytes`) for prompt injection.
#[must_use]
pub fn format_skill_full(skill: &Skill, max_bytes: usize) -> String {
    let mut out = format!("### {}\nWhen: {}", skill.name.trim(), skill.work.trim());
    if !skill.how.trim().is_empty() {
        let _ = write!(out, "\nHow: {}", skill.how.trim());
    }
    if !skill.form.trim().is_empty() {
        let _ = write!(out, "\nForm: {}", skill.form.trim());
    }
    if let Some(model) = skill.model.as_deref().filter(|m| !m.trim().is_empty()) {
        let _ = write!(out, "\nPreferred model: {}", model.trim());
    }
    if !skill.examples.is_empty() {
        out.push_str("\nExamples:");
        for ex in skill.examples.iter().rev().take(6) {
            let label = if ex.accepted {
                "More like this"
            } else {
                "Less like this"
            };
            let note = if ex.note.trim().is_empty() {
                String::new()
            } else {
                format!(" ({})", ex.note.trim())
            };
            let line = format!("\n- [{label}{note}] {}", ex.text.trim());
            if out.len().saturating_add(line.len()) > max_bytes {
                break;
            }
            out.push_str(&line);
        }
    }
    tilo_actions::text::clip_bytes(&out, max_bytes).to_owned()
}

/// Extract the user's own request words prior to appended context/conversation/learned blocks.
#[must_use]
pub fn own_words(request: &str) -> &str {
    [
        "\n\nWhat you learned about this person",
        "\n\nLive connections right now:",
        "\n\nActive assistant setup:",
        "\n\nPrivate context SNAPSHOT",
    ]
    .iter()
    .filter_map(|marker| request.find(marker))
    .min()
    .and_then(|end| request.get(..end))
    .unwrap_or(request)
}

#[must_use]
pub fn format_for_request(
    scope: SkillScope,
    kept: &Skills,
    request: &str,
    reads: impl Fn(&str) -> bool,
) -> String {
    let meta = scope.meta();
    let mut skills: Vec<&Skill> = kept
        .skills
        .iter()
        .filter(|(id, s)| reads(id.as_str()) && !s.name.trim().is_empty())
        .map(|(_, s)| s)
        .collect();
    if skills.is_empty() {
        return String::new();
    }
    skills.sort_by_key(|s| std::cmp::Reverse(s.at));
    let mut said = meta.told_header.to_owned();
    for s in skills.iter().take(meta.named_cap) {
        let work: String = s.work.trim().chars().take(FOR_CHARS).collect();
        let _ = write!(said, "\n- {}: {work}", s.name.trim());
    }
    let more = skills.len().saturating_sub(meta.named_cap);
    if more > 0 {
        let hint = if meta.allow_model_param {
            "`tilo.skills/chat.skills`"
        } else {
            "`tilo.skills/chat.skills` with `scope: \"workspace\"`"
        };
        let _ = write!(said, "\n({more} more: read {hint})");
    }
    let job = own_words(request);
    let mut fitting = skills.iter().filter(|s| skill_fits(s, job)).take(IN_FULL);
    if let Some(first) = fitting.next() {
        let _ = write!(
            said,
            "{}\n\n{}",
            meta.told_in_full_header,
            format_skill_full(first, FULL_BYTES)
        );
        for s in fitting {
            let _ = write!(said, "\n\n{}", format_skill_full(s, FULL_BYTES));
        }
    }
    said
}

#[must_use]
pub fn keeps(turn: &Turn) -> Option<[u8; 32]> {
    learned::keeps(turn)
}

#[must_use]
pub fn told_how(turn: &Turn) -> &'static str {
    if keeps(turn).is_some() { TOLD_HOW } else { "" }
}

/// Build the skills prompt block (personal + handed sub-agent + workspace shared) for `turn`.
pub async fn told_turn_additions(
    workspaces: &Workspaces,
    supervision: Option<&Supervision>,
    workspace: &str,
    turn: &Turn,
) -> String {
    let services = PersonServices::of(workspaces);
    let mut out = String::new();
    if let Some(keeper) = keeps(turn)
        && let Some(kept) = services.skills_of(&keeper, workspace).await
    {
        out.push_str(&format_for_request(
            SkillScope::Person,
            &kept,
            &turn.request,
            |_| true,
        ));
    }
    if turn.agent.is_sub()
        && let Some(keeper) = learned::owner_asking(&turn.agent, &turn.person)
    {
        let (svc, ws, id, made) = (
            services.clone(),
            workspace.to_owned(),
            turn.agent.id.0.clone(),
            turn.agent.created_at,
        );
        let handed = tokio::task::spawn_blocking(move || {
            svc.skill_handed(&keeper, &ws, &id)
                .filter(|h| h.is_for(made))
        })
        .await
        .ok()
        .flatten();
        if let Some(handed) = handed
            && let Some(kept) = services.skills_of(&keeper, workspace).await
            && let Some((_, skill)) = kept
                .skills
                .iter()
                .find(|(id, _)| id.as_str() == handed.skill)
        {
            let _ = write!(
                out,
                "{HANDED_HEADER}\n{}",
                format_skill_full(skill, HANDED_BYTES)
            );
        }
    }
    if let Some(sup) = supervision {
        let ws_skills = sup.workspace_skills().list(workspace);
        if !ws_skills.is_empty() {
            out.push_str(&format_for_request(
                SkillScope::Workspace,
                &ws_skills,
                &turn.request,
                |_| true,
            ));
        }
    }
    out
}

/// A skill selected to be handed to a newly started sub-agent.
#[derive(Clone, Debug)]
pub struct Handed {
    pub keeper: [u8; 32],
    pub skill: String,
    pub model: Option<String>,
}

impl Handed {
    pub fn apply_model(&self, model: &mut Option<String>) {
        if model.as_deref().is_none_or(|m| m.trim().is_empty()) {
            model.clone_from(&self.model);
        }
    }

    pub async fn kept_for(
        &self,
        workspaces: &Workspaces,
        workspace: &str,
        (id, made_ms): (&str, Option<i64>),
    ) -> Result<(), String> {
        let handed = HandedSkill {
            skill: self.skill.clone(),
            at_ms: tilo_clock::unix_now_ms_i64(),
            made_ms,
        };
        keep_handed(workspaces, workspace, (self.keeper, id), Some(handed)).await
    }

    pub async fn taken_from(&self, workspaces: &Workspaces, workspace: &str, id: &str) {
        if let Err(error) = keep_handed(workspaces, workspace, (self.keeper, id), None).await {
            tracing::warn!(%workspace, %id, %error, "could not clear handed sub-agent skill");
        }
    }
}

async fn keep_handed(
    workspaces: &Workspaces,
    workspace: &str,
    (keeper, id): ([u8; 32], &str),
    handed: Option<HandedSkill>,
) -> Result<(), String> {
    let (svc, workspace, id) = (
        PersonServices::of(workspaces),
        workspace.to_owned(),
        id.to_owned(),
    );
    tokio::task::spawn_blocking(move || svc.hand_skill(&keeper, &workspace, &id, handed))
        .await
        .map_err(|e| e.to_string())?
}

async fn check_skill_model(
    workspaces: &Workspaces,
    keeper: [u8; 32],
    model: Option<String>,
    on_err: impl FnOnce(String) -> String + Send + 'static,
) -> Result<(), String> {
    let Some(model) = model else {
        return Ok(());
    };
    let svc = PersonServices::of(workspaces);
    tokio::task::spawn_blocking(move || svc.person_links_model(&keeper, &model).map_err(on_err))
        .await
        .map_err(|e| e.to_string())?
}

pub async fn for_sub_agent(
    workspaces: &Workspaces,
    workspace: &str,
    keeper: &[u8; 32],
    named: &str,
) -> Result<Handed, String> {
    let svc = PersonServices::of(workspaces);
    let kept = svc.skills_of(keeper, workspace).await.unwrap_or_default();
    let (id, skill) = kept.named(named).ok_or_else(|| {
        format!(
            "no skill is kept under the id or the name {named:?}: read `tilo.skills/chat.skills` for the skills there are, or start the sub-agent without one"
        )
    })?;
    let (skill_id, skill_name, skill_model) = (id, skill.name.clone(), skill.model.clone());
    check_skill_model(workspaces, *keeper, skill_model.clone(), move |why| {
        format!(
            "the skill {skill_name:?} names a model that cannot be asked: {why} Correct the skill's model, or start the sub-agent without the skill."
        )
    })
    .await?;
    Ok(Handed {
        keeper: *keeper,
        skill: skill_id,
        model: skill_model,
    })
}

pub async fn handed_on(
    workspaces: &Workspaces,
    workspace: &str,
    (lead, keeper): (&Agent, &[u8; 32]),
    named: &str,
) -> Result<Handed, String> {
    let (svc, ws, id, made, owner_copy) = (
        PersonServices::of(workspaces),
        workspace.to_owned(),
        lead.id.0.clone(),
        lead.created_at,
        *keeper,
    );
    let own = tokio::task::spawn_blocking(move || {
        svc.skill_handed(&owner_copy, &ws, &id)
            .filter(|h| h.is_for(made))
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| NONE_TO_HAND.to_owned())?;
    let kept = PersonServices::of(workspaces)
        .skills_of(keeper, workspace)
        .await
        .unwrap_or_default();
    let (id, skill) = kept
        .skills
        .iter()
        .find(|(id, _)| id.as_str() == own.skill)
        .ok_or_else(|| NONE_TO_HAND.to_owned())?;
    if !kept.named(named).is_some_and(|(n, _)| n == *id) {
        return Err(NOT_ITS_OWN.to_owned());
    }
    let (skill_id, skill_model) = (id.clone(), skill.model.clone());
    check_skill_model(workspaces, *keeper, skill_model.clone(), |_| {
        MODEL_GONE.to_owned()
    })
    .await?;
    Ok(Handed {
        keeper: *keeper,
        skill: skill_id,
        model: skill_model,
    })
}

#[must_use]
pub fn workspace_role_permits(role: Option<Role>, action: &str) -> bool {
    role.is_some_and(|r| action == person_skills::READ || r.includes(Role::Editor))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequestedScope {
    Default,
    Personal,
    Workspace,
}

fn parse_scope(given: &Map<String, Value>) -> Result<RequestedScope, NotTaken> {
    let bad = || NotTaken::InvalidRequest {
        reason: "scope must be `personal` or `workspace`".to_owned(),
    };
    match given.get("scope") {
        None | Some(Value::Null) => Ok(RequestedScope::Default),
        Some(Value::String(raw)) => match raw.trim() {
            "" => Ok(RequestedScope::Default),
            "personal" => Ok(RequestedScope::Personal),
            "workspace" => Ok(RequestedScope::Workspace),
            _ => Err(bad()),
        },
        Some(_) => Err(bad()),
    }
}

fn path_item<'a>(resource: &'a str, prefix: &str) -> Option<&'a str> {
    resource
        .strip_prefix(prefix)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('/'))
}

fn arg_str<'a>(given: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    given
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Turn-scoped [`TurnProvider`] exposing personal and workspace-shared skills (`tilo.skills`).
pub struct TurnSkills {
    workspaces: Workspaces,
    supervision: Option<Arc<Supervision>>,
    workspace: String,
    workspace_id: WorkspaceId,
    agent: Agent,
    personal_owner: Option<[u8; 32]>,
    offered: Vec<CatalogueRow>,
}

impl TurnSkills {
    #[must_use]
    pub fn for_turn(
        workspaces: &Workspaces,
        supervision: Option<Arc<Supervision>>,
        workspace: &str,
        workspace_id: WorkspaceId,
        turn: &Turn,
    ) -> Option<Arc<Self>> {
        let personal_owner = keeps(turn);
        if personal_owner.is_none() && supervision.is_none() {
            return None;
        }
        let offered = rows(personal_owner.is_some());
        Some(Arc::new(Self {
            workspaces: workspaces.clone(),
            supervision,
            workspace: workspace.to_owned(),
            workspace_id,
            agent: turn.agent.clone(),
            personal_owner,
            offered,
        }))
    }

    async fn workspace_role(&self, caller: &Caller) -> Option<Role> {
        let person = caller.user_public_key().map(hex::encode)?;
        let (_, people) = self.workspaces.membership(&self.workspace).await.ok()?;
        people
            .get(&person)
            .filter(|m| !m.removed && !m.banned)
            .and_then(|m| match m.role.trim().to_ascii_lowercase().as_str() {
                "owner" => Some(Role::Owner),
                "moderator" => Some(Role::Moderator),
                "editor" => Some(Role::Editor),
                "commenter" => Some(Role::Commenter),
                "viewer" => Some(Role::Viewer),
                _ => None,
            })
    }

    async fn take(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationUpdate, NotTaken> {
        let asked = PersonServices::of(&self.workspaces)
            .asked_turn_of(self.workspace_id, caller)
            .await?;
        if asked.agent != self.agent.member() {
            return Err(NotTaken::UnknownAction);
        }
        let resource = request.target.address.resource.as_str();
        if resource != RESOURCE && !resource.starts_with(SKILL_ITEM_PREFIX) {
            return Err(NotTaken::UnknownAction);
        }
        let action = request.target.address.action.as_str();
        let mut given = match &request.argument {
            InvokeArgument::Json(map) => map.clone(),
            _ => Map::new(),
        };
        let requested = parse_scope(&given)?;
        given.remove("scope");
        if action != person_skills::WRITE
            && let Some(id) = path_item(resource, SKILL_ITEM_PREFIX)
            && !given.contains_key("skill")
        {
            given.insert("skill".into(), Value::String(id.to_owned()));
        }
        let target_personal = match requested {
            RequestedScope::Personal => Some(self.personal_owner.ok_or(NotTaken::NotPermitted)?),
            RequestedScope::Workspace => None,
            RequestedScope::Default => self.personal_owner,
        };
        let done = match target_personal {
            Some(keeper) => self.run_personal(keeper, action, &given).await?,
            None => {
                if !workspace_role_permits(self.workspace_role(caller).await, action) {
                    return Err(NotTaken::NotPermitted);
                }
                self.run_workspace(action, &given)?
            }
        };
        Ok(match done {
            Ok(value) => InvocationUpdate::Succeeded {
                invocation: request.invocation,
                output: ActionOutput {
                    value: Some(value),
                    resources: Vec::new(),
                },
            },
            Err(message) => InvocationUpdate::Failed {
                invocation: request.invocation,
                error: ActionFailure {
                    code: "refused".to_owned(),
                    message,
                    details: None,
                    retryable: false,
                },
            },
        })
    }

    async fn run_personal(
        &self,
        keeper: [u8; 32],
        action: &str,
        given: &Map<String, Value>,
    ) -> Result<Result<Value, String>, NotTaken> {
        let svc = PersonServices::of(&self.workspaces);
        if action == person_skills::READ {
            let kept = svc
                .skills_of(&keeper, &self.workspace)
                .await
                .unwrap_or_default();
            return Ok(read_view(SkillScope::Person, &kept, given));
        }
        match svc
            .skills_action(
                &keeper,
                &self.workspace,
                Some(&self.agent.id.0),
                (action, given),
            )
            .await
        {
            Ok(Some(id)) => {
                let kept = svc
                    .skills_of(&keeper, &self.workspace)
                    .await
                    .unwrap_or_default();
                Ok(read_view(
                    SkillScope::Person,
                    &kept,
                    &Map::from_iter([("skill".into(), Value::String(id))]),
                ))
            }
            Ok(None) => Ok(Ok(json!({"scope": "personal", "forgotten": true}))),
            Err(not) => map_not_changed(not),
        }
    }

    fn run_workspace(
        &self,
        action: &str,
        given: &Map<String, Value>,
    ) -> Result<Result<Value, String>, NotTaken> {
        let Some(sup) = &self.supervision else {
            return Ok(Err(
                "Workspace skills are not enabled on this server.".to_owned()
            ));
        };
        if action == person_skills::READ {
            let kept = sup.workspace_skills().list(&self.workspace);
            return Ok(read_view(SkillScope::Workspace, &kept, given));
        }
        if given
            .get("model")
            .and_then(Value::as_str)
            .is_some_and(|m| !m.trim().is_empty())
        {
            return Ok(Err(
                "Workspace skills cannot name a personal model provider.".to_owned(),
            ));
        }
        let mut clean = given.clone();
        clean.remove("model");
        match sup.workspace_skills().apply(
            &self.workspace,
            Some(&self.agent.id.0),
            (action, &clean),
        ) {
            Ok(Some(id)) => {
                let kept = sup.workspace_skills().list(&self.workspace);
                Ok(read_view(
                    SkillScope::Workspace,
                    &kept,
                    &Map::from_iter([("skill".into(), Value::String(id))]),
                ))
            }
            Ok(None) => Ok(Ok(json!({"scope": "workspace", "forgotten": true}))),
            Err(not) => map_not_changed(not),
        }
    }
}

impl TurnProvider for TurnSkills {
    fn providers(&self, _caller: &Caller) -> Vec<CatalogueProvider> {
        if self.offered.is_empty() {
            return Vec::new();
        }
        vec![CatalogueProvider {
            provider: PROVIDER.to_owned(),
            app_id: PROVIDER.to_owned(),
            workspace: self.workspace.clone(),
            document_id: String::new(),
            browsable: true,
        }]
    }

    fn rows(&self, _caller: &Caller, query: &CatalogueQuery) -> Option<Rows> {
        (query.provider.as_deref() == Some(PROVIDER) && !self.offered.is_empty())
            .then(|| Pending::ready(Ok(self.offered.clone())))
    }

    fn takes(&self, target: &RemoteActionTarget) -> bool {
        target.provider == PROVIDER
    }

    fn invoke(self: Arc<Self>, caller: Caller, request: InvokeRequest) -> Ending {
        Box::pin(async move { self.take(&caller, &request).await })
    }
}

pub fn map_not_changed(not: NotChanged) -> Result<Result<Value, String>, NotTaken> {
    match not {
        NotChanged::Unknown => Err(NotTaken::UnknownAction),
        NotChanged::Unreadable(reason) => Err(NotTaken::InvalidRequest { reason }),
        NotChanged::Refused(why) => Ok(Err(why)),
    }
}

pub fn read_view(
    scope: SkillScope,
    kept: &Skills,
    given: &Map<String, Value>,
) -> Result<Value, String> {
    let meta = scope.meta();
    if let Some(named) = arg_str(given, "skill") {
        return kept
            .named(named)
            .map(|(id, skill)| json!({"scope": meta.scope_name, "skill": SkillView::of(&id, skill)}))
            .ok_or_else(|| {
                if meta.allow_model_param {
                    format!(
                        "no skill is kept under the id or the name {named:?}: read `tilo.skills/chat.skills` without `skill` for the skills there are"
                    )
                } else {
                    format!(
                        "no workspace skill is kept under the id or the name {named:?}: read `tilo.skills/chat.skills` with `scope: \"workspace\"` without `skill` for the workspace skills there are"
                    )
                }
            });
    }
    let mut skills: Vec<_> = kept.skills.iter().collect();
    skills.sort_by_key(|(_, s)| std::cmp::Reverse(s.at));
    let listed: Vec<Value> = skills
        .into_iter()
        .map(|(id, s)| {
            let mut e = json!({
                "id": id,
                "name": s.name,
                "work": s.work,
                "examples": s.examples.len(),
            });
            if meta.allow_model_param
                && let Some(m) = e.as_object_mut()
            {
                m.insert("model".into(), json!(s.model));
            }
            e
        })
        .collect();
    Ok(json!({"scope": meta.scope_name, "skills": listed}))
}

const MODEL_DOC: &str = "The model the work is done with, as provider/model, the provider by the name your person gave it: one they linked. Leave it out for their choice for the kind of work.";

fn words(name: &'static str, about: &'static str) -> ActionParam {
    ActionParam::optional(name, ParamType::Text, about)
}
fn needed(name: &'static str, about: &'static str) -> ActionParam {
    ActionParam::required(name, ParamType::Text, about)
}
fn named_param() -> ActionParam {
    needed("skill", "The skill, by its name or its id.")
}
fn scope_param(include_personal: bool) -> ActionParam {
    if include_personal {
        words(
            "scope",
            "Which skills to target: `personal` (default, private to your person) or `workspace` (shared across this workspace).",
        )
        .with_choices(["personal", "workspace"])
    } else {
        words(
            "scope",
            "Which skills to target: `workspace` (shared across this workspace).",
        )
        .with_choices(["workspace"])
    }
}

#[must_use]
pub fn rows(include_personal: bool) -> Vec<CatalogueRow> {
    let mut write_params = vec![
        needed("name", "What it is called, in a few words."),
        needed(
            "work",
            "The kind of work it is for, in a sentence or two: when it applies.",
        ),
        needed(
            "how",
            "How that work is done here, step by step where that helps.",
        ),
        words("form", "The form the result takes."),
    ];
    let mut correct_params = vec![
        named_param(),
        words("name", "What it is called now."),
        words("work", "The kind of work it is for now."),
        words("how", "How the work is done now."),
        words("form", "The form the result takes now."),
    ];
    if include_personal {
        write_params.push(words("model", MODEL_DOC));
        correct_params.push(words("model", MODEL_DOC));
    }
    write_params.push(scope_param(include_personal));
    correct_params.push(scope_param(include_personal));
    vec![
        row(
            (person_skills::READ, "Read skills", ActionKind::Read),
            if include_personal {
                "Read personal skills (default) or workspace-shared skills (`scope: \"workspace\"`): each by name and purpose, or one in full with `skill`."
            } else {
                "Read workspace-shared skills agreed across this workspace: each by name and purpose, or one in full with `skill`."
            },
            vec![
                words("skill", "One skill, by its name or its id."),
                scope_param(include_personal),
            ],
        ),
        row(
            (person_skills::WRITE, "Write skill", ActionKind::Undoable),
            "Write down how a kind of work is done (personal by default, or workspace-shared with `scope: \"workspace\"`; never put personal data or personal model providers in workspace skills).",
            write_params,
        ),
        row(
            (
                person_skills::CORRECT,
                "Correct skill",
                ActionKind::Undoable,
            ),
            "Correct a skill (personal by default, or workspace-shared with `scope: \"workspace\"`): only what you name changes, and an empty form or model takes it away.",
            correct_params,
        ),
        row(
            (
                person_skills::KEEP_EXAMPLE,
                "Keep example",
                ActionKind::Undoable,
            ),
            "Keep an accepted or rejected result as an example on the skill that made it. The newest examples stay.",
            vec![
                named_param(),
                needed("text", "The result, or the part of it that is meant."),
                ActionParam::required(
                    "accepted",
                    ParamType::Boolean,
                    "True for more like this, false for less like this.",
                ),
                words("note", "What was said about it."),
                scope_param(include_personal),
            ],
        ),
        row(
            (
                person_skills::DROP_EXAMPLE,
                "Take example out",
                ActionKind::Undoable,
            ),
            "Take an example out of a skill.",
            vec![
                named_param(),
                needed("example", "The example, by its id: read the skill for it."),
                scope_param(include_personal),
            ],
        ),
        row(
            (person_skills::FORGET, "Forget skill", ActionKind::Undoable),
            "Forget a skill when it is no longer used: no later turn is told it.",
            vec![named_param(), scope_param(include_personal)],
        ),
    ]
}

fn row(
    (action, label, kind): (&str, &str, ActionKind),
    description: &str,
    params: Vec<ActionParam>,
) -> CatalogueRow {
    let is_read = kind == ActionKind::Read;
    let mut contract = ActionContract {
        kind,
        ..ActionContract::default()
    };
    contract.set_audience(Audience::Agents);
    if is_read {
        contract.tags.push(DOCUMENT_READ_TAG.to_owned());
    }
    let mut desc = published(
        tilo_actions::ActionAddress::new(RESOURCE, action),
        (RESOURCE, "Skills"),
        label,
        description,
        kind,
        params,
    );
    desc.kind = if is_read {
        OperationKind::View
    } else {
        OperationKind::Effect
    };
    desc.contract = contract;
    CatalogueRow::for_action(PROVIDER, PROVIDER, desc)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are assertions"
    )]

    use super::*;

    fn sample_skills() -> Skills {
        let mut book = Skills::default();
        for (at, name, work, how) in [
            (
                1_000,
                "Weekly report",
                "A request for the weekly status report",
                "Say what moved first.",
            ),
            (
                2_000,
                "Market analysis",
                "Analysing a competitive market for the person",
                "One row per company.",
            ),
        ] {
            let args = json!({"name": name, "work": work, "how": how})
                .as_object()
                .cloned()
                .unwrap();
            person_skills::apply_skill_verb(
                &mut book,
                (person_skills::WRITE, &args),
                (Some("ada"), at),
                |_| Ok(()),
            )
            .unwrap();
        }
        book
    }

    #[test]
    fn formatting_matching_rows_and_scope_parsing() {
        let kept = sample_skills();
        let names = "\n- Market analysis: Analysing a competitive market for the person\n- Weekly report: A request for the weekly status report";
        let rendered = format_for_request(
            SkillScope::Person,
            &kept,
            "Please do a market analysis for bikes.",
            |_| true,
        );
        assert!(
            rendered.contains(&format!("{TOLD}{names}{TOLD_IN_FULL}")),
            "{rendered}"
        );
        assert!(rendered.contains("One row per company."), "{rendered}");

        let with_ctx =
            "Book a table.\n\nWhat you learned about this person:\n- Likes weekly report";
        assert_eq!(
            format_for_request(SkillScope::Person, &kept, with_ctx, |_| true),
            format!("{TOLD}{names}")
        );

        let handed = Handed {
            keeper: [7; 32],
            skill: "m".into(),
            model: Some("Anthropic/c".into()),
        };
        let mut m1 = None;
        let mut m2 = Some("Google/g".to_owned());
        handed.apply_model(&mut m1);
        handed.apply_model(&mut m2);
        assert_eq!(
            (m1.as_deref(), m2.as_deref()),
            (Some("Anthropic/c"), Some("Google/g"))
        );

        let offered = rows(true);
        assert_eq!(offered.len(), 6);
        assert!(
            offered[0]
                .action
                .as_ref()
                .unwrap()
                .contract
                .reads_document()
        );
        assert_eq!(
            read_view(SkillScope::Person, &kept, &Map::new()).unwrap()["skills"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            parse_scope(&Map::from_iter([("scope".into(), json!("workspace"))])),
            Ok(RequestedScope::Workspace)
        );
        assert!(parse_scope(&Map::from_iter([("scope".into(), json!("bad"))])).is_err());
    }
}
