//! Lasting and single-use asking permissions (`so.tilo.assistant` / `assistant.asking`).

pub mod kept_asks;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tilo_action_policy::{Answer, Context, Grant, Grantee, Level, Party, TreePath};
use tilo_action_types::{ActionKind, KindSet, Lifetime};
use tilo_actions::remote::asking::{
    self, ActionName, AgentName, Asked, AskedBy, Call, MAX_NAME_BYTES, MAX_WORDS_BYTES, Permission,
    Permissions, Source, TakeBack, Thing, Waiting, WaitingQuestions, Words,
};
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeRequest, RemoteActionTarget, VAULT_ITEM_KIND,
};
use tilo_lock::MutexRecover as _;
use tilo_member_types::PersonId;
use tilo_user_identity::DeviceCert;
use tilo_workspace_records::accounts as workspace_accounts;
use tilo_workspace_records::connections as workspace_connections;
use tilo_workspace_records::models as workspace_models;
use tilo_workspace_records::vault as workspace_vault;

use crate::PersonServices;
use crate::person_doc_store::PersonJsonCache;
use crate::person_settings::{answer, argument};

pub const KIND: &str = asking::PERMISSIONS;
pub const MAX_PERMISSIONS: usize = 256;
pub const ONCE_TTL_MS: u64 = 15 * 60 * 1_000;
pub const MAX_EPHEMERAL_ONCE: usize = 256;

pub const EGRESS_PROVIDER: &str = "tilo.egress";
pub const EGRESS_KIND: &str = "egress";
pub const EGRESS_READ_ACTION: &str = "read";
pub const EGRESS_OUTSIDE_ACTION: &str = "outside";
pub const SSH_SIGN_ACTION: &str = "ssh-sign";

const MAX_STORE_BYTES: u64 = 1024 * 1024;
const ERR_TOO_LARGE: &str = "lasting permissions store exceeds storage limit";
const NOT_NAMED: &str = "A lasting permission names its agent, its action and its workspace";
const LASTING_NOT_ALLOWED: &str = "That action is asked about each time and cannot last always";
const TOO_MANY: &str = "Too many permissions last already: take one back first";
const NONE_STANDS: &str = "No such permission stands";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskingDecision {
    Lasting(String),
    Once,
}

#[must_use]
pub fn may_grant_lasting(scope: &Asked) -> bool {
    if !scope.is_named() {
        return false;
    }
    let (p, a) = (scope.action.provider.as_str(), scope.action.action.as_str());
    if matches!(
        (p, a),
        (workspace_vault::PROVIDER, workspace_vault::WEB_CALL)
            | (EGRESS_PROVIDER, EGRESS_OUTSIDE_ACTION)
            | (tilo_app_id::apps::MAIL, "send")
    ) {
        return false;
    }
    let needs_res = p == workspace_vault::PROVIDER
        || p == EGRESS_PROVIDER
        || p == workspace_connections::PROVIDER
        || (p == tilo_app_id::apps::MAIL && a == "add-mail")
        || (p == workspace_accounts::PROVIDER && a == workspace_accounts::ADD_MAIL)
        || (p == workspace_models::PROVIDER && a == workspace_models::SET_KEY);
    !needs_res || scope.on.as_ref().is_some_and(|t| !t.resource.is_empty())
}

#[must_use]
pub fn is_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[must_use]
pub fn id_of(scope: &Asked) -> Option<String> {
    Some(
        blake3::hash(&serde_json::to_vec(scope).ok()?)
            .to_hex()
            .chars()
            .take(32)
            .collect(),
    )
}

#[must_use]
pub fn names_a_question(by: &AskedBy) -> bool {
    [&by.workspace, &by.conversation, &by.message]
        .into_iter()
        .all(|n| !n.is_empty() && n.len() <= MAX_NAME_BYTES && !n.chars().any(char::is_control))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeptPermission {
    id: String,
    scope: Asked,
    name: String,
    words: Words,
    since_ms: u64,
    #[serde(default)]
    asked_by: Option<AskedBy>,
    #[serde(default)]
    used_times: u64,
    #[serde(default)]
    last_used_ms: Option<u64>,
}

fn make_scope(
    workspace: &str,
    agent: &str,
    provider: &str,
    kind: &str,
    action: &str,
    document: &str,
    resource: &str,
) -> Asked {
    Asked {
        workspace: workspace.to_owned(),
        agent: agent.to_owned(),
        action: ActionName {
            provider: provider.to_owned(),
            kind: kind.to_owned(),
            action: action.to_owned(),
        },
        on: Some(Thing {
            document: document.to_owned(),
            resource: resource.to_owned(),
        }),
    }
}

#[must_use]
pub fn vault_use_scope(
    workspace: &str,
    agent: &str,
    target: &RemoteActionTarget,
    item: &str,
    places: &[String],
) -> Asked {
    let mut canonical: Vec<&str> = places
        .iter()
        .map(String::as_str)
        .filter(|p| !p.is_empty())
        .collect();
    canonical.sort_unstable();
    canonical.dedup();
    make_scope(
        workspace,
        agent,
        &target.provider,
        VAULT_ITEM_KIND,
        &target.address.action,
        item,
        &canonical.join(","),
    )
}

#[must_use]
pub fn vault_web_call_scope(ws: &str, agent: &str, digest_hex: &str) -> Asked {
    make_scope(
        ws,
        agent,
        workspace_vault::PROVIDER,
        VAULT_ITEM_KIND,
        workspace_vault::WEB_CALL,
        "",
        digest_hex,
    )
}

#[must_use]
pub fn vault_page_fill_scope(ws: &str, agent: &str, item: &str, site: &str) -> Asked {
    make_scope(
        ws,
        agent,
        workspace_vault::PROVIDER,
        VAULT_ITEM_KIND,
        workspace_vault::FILL_PAGE,
        item,
        site,
    )
}

#[must_use]
pub fn egress_read_scope(ws: &str, agent: &str, item: &str, origin: &str) -> Asked {
    make_scope(
        ws,
        agent,
        EGRESS_PROVIDER,
        EGRESS_KIND,
        EGRESS_READ_ACTION,
        item,
        origin,
    )
}

#[must_use]
pub fn egress_once_scope(ws: &str, agent: &str, digest: &str) -> Asked {
    make_scope(
        ws,
        agent,
        EGRESS_PROVIDER,
        EGRESS_KIND,
        EGRESS_OUTSIDE_ACTION,
        "",
        digest,
    )
}

#[must_use]
pub fn ssh_sign_scope(ws: &str, agent: &str, item: &str, place: &str) -> Asked {
    make_scope(
        ws,
        agent,
        EGRESS_PROVIDER,
        EGRESS_KIND,
        SSH_SIGN_ACTION,
        item,
        place,
    )
}

#[must_use]
pub fn ssh_once_scope(ws: &str, agent: &str, digest: &str) -> Asked {
    make_scope(
        ws,
        agent,
        EGRESS_PROVIDER,
        EGRESS_KIND,
        EGRESS_OUTSIDE_ACTION,
        "ssh-sign",
        digest,
    )
}

#[derive(Clone, Debug)]
struct EphemeralOnceEntry {
    id: String,
    scope: Asked,
    grant: Grant,
    seq: u64,
}

#[derive(Default)]
struct EphemeralOnceState {
    next_seq: u64,
    by_person: BTreeMap<[u8; 32], Vec<EphemeralOnceEntry>>,
}

#[derive(Default)]
struct EphemeralOnceGrants(Mutex<EphemeralOnceState>);

impl EphemeralOnceGrants {
    fn grant_once(&self, person: &[u8; 32], scope: Asked, now_ms: u64) -> Result<(), String> {
        if !scope.is_named() {
            return Err(NOT_NAMED.to_owned());
        }
        let owner = PersonId::from_root(*person);
        let path = scope_tree_path(&scope);
        let agent = scope.agent.clone();
        let lifetime = Lifetime::Until(now_ms.saturating_add(ONCE_TTL_MS));
        let mut state = self.0.lock_recover();
        let seq = state.next_seq;
        state.next_seq = state.next_seq.saturating_add(1);
        let id = format!("once-{seq:016x}");
        let grant = Grant::new(
            id.clone(),
            Grantee::agent(agent, owner.clone()),
            path,
            KindSet::ALL,
            Answer::Allow,
            Grantee::person(owner),
        )
        .with_lifetime(lifetime);
        let bucket = state.by_person.entry(*person).or_default();
        bucket.retain(|e| e.grant.lifetime.is_live_at(Some(now_ms)));
        if bucket.len() >= MAX_EPHEMERAL_ONCE
            && let Some(oldest) = bucket
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.seq)
                .map(|(i, _)| i)
        {
            bucket.remove(oldest);
        }
        bucket.push(EphemeralOnceEntry {
            id,
            scope,
            grant,
            seq,
        });
        drop(state);
        Ok(())
    }

    fn decide_and_spend(
        &self,
        person: &[u8; 32],
        lasting: Option<&BTreeMap<String, KeptPermission>>,
        asked: &Asked,
        now_ms: u64,
    ) -> Option<AskingDecision> {
        if !asked.is_named() {
            return None;
        }
        let mut grants: Vec<Grant> = lasting
            .into_iter()
            .flat_map(BTreeMap::values)
            .map(|e| to_policy_grant(person, e))
            .collect();
        let winning_id = {
            let mut state = self.0.lock_recover();
            if let Some(bucket) = state.by_person.get_mut(person) {
                bucket.retain(|e| e.grant.lifetime.is_live_at(Some(now_ms)));
                if bucket.is_empty() {
                    state.by_person.remove(person);
                }
            }
            if let Some(bucket) = state.by_person.get(person) {
                grants.extend(bucket.iter().map(|e| e.grant.clone()));
            }
            let winning = decide_policy_grant(person, &grants, asked, now_ms)?;
            let id = winning.id.as_str().to_owned();
            if id.starts_with("once-") {
                let bucket = state.by_person.get_mut(person)?;
                let pos = bucket
                    .iter()
                    .position(|e| e.id == id && e.scope.covers(asked))?;
                bucket.remove(pos);
                if bucket.is_empty() {
                    state.by_person.remove(person);
                }
                drop(state);
                return Some(AskingDecision::Once);
            }
            drop(state);
            id
        };
        let kept = lasting?.get(&winning_id)?;
        (kept.id == winning_id && kept.scope.covers(asked))
            .then(|| AskingDecision::Lasting(kept.id.clone()))
    }
}

#[derive(Default)]
struct WaitingIndex(Mutex<BTreeMap<String, Vec<(String, Waiting)>>>);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AskingStore {
    #[serde(default)]
    permissions: BTreeMap<String, KeptPermission>,
}

#[derive(Default)]
pub(crate) struct Held {
    asks: kept_asks::KeptAsks,
    waiting: WaitingIndex,
    permissions: PersonJsonCache<AskingStore>,
    once: EphemeralOnceGrants,
}

#[derive(Clone, Debug)]
pub struct Allowing {
    pub scope: Asked,
    pub name: String,
    pub words: Words,
    pub asked_by: Option<AskedBy>,
}

fn scope_tree_path(scope: &Asked) -> TreePath {
    let path = TreePath::workspace(&scope.workspace)
        .app(&scope.action.provider)
        .kind(&scope.action.kind);
    let path = match &scope.on {
        Some(t) => path.resource(format!(
            "{}:{}:{}",
            t.document.len(),
            t.document,
            t.resource
        )),
        None => path.any(Level::Resource),
    };
    path.action(&scope.action.action)
}

fn to_policy_grant(person: &[u8; 32], entry: &KeptPermission) -> Grant {
    let owner = PersonId::from_root(*person);
    Grant::new(
        entry.id.clone(),
        Grantee::agent(entry.scope.agent.clone(), owner.clone()),
        scope_tree_path(&entry.scope),
        KindSet::ALL,
        Answer::Allow,
        Grantee::person(owner),
    )
}

fn decide_policy_grant(
    person: &[u8; 32],
    grants: &[Grant],
    asked: &Asked,
    now_ms: u64,
) -> Option<Grant> {
    if !asked.is_named() || grants.is_empty() {
        return None;
    }
    let owner = PersonId::from_root(*person);
    let party = Party::new(vec![Grantee::agent(asked.agent.clone(), owner)], grants);
    let decision = party.decide(
        &scope_tree_path(asked),
        ActionKind::Undoable,
        &Context::at(now_ms),
    );
    (decision.answer == Answer::Allow)
        .then(|| decision.grant().cloned())
        .flatten()
}

fn decide_lasting(
    person: &[u8; 32],
    entries: &BTreeMap<String, KeptPermission>,
    asked: &Asked,
    now_ms: u64,
) -> Option<String> {
    let grants: Vec<Grant> = entries
        .values()
        .map(|e| to_policy_grant(person, e))
        .collect();
    let winning = decide_policy_grant(person, &grants, asked, now_ms)?;
    let kept = entries.get(winning.id.as_str())?;
    (kept.id == winning.id.as_str() && kept.scope.covers(asked)).then(|| kept.id.clone())
}

fn worded(text: &str) -> String {
    let mut kept = String::new();
    for ch in text.chars().filter(|ch| !ch.is_control()) {
        if kept.len().saturating_add(ch.len_utf8()) > MAX_WORDS_BYTES {
            break;
        }
        kept.push(ch);
    }
    kept.trim().to_owned()
}

fn view(kept: KeptPermission) -> Permission {
    let mut arguments = Map::new();
    arguments.insert("permission".to_owned(), json!(kept.id));
    Permission {
        id: kept.id,
        source: Source::Asking,
        agent: AgentName {
            id: kept.scope.agent,
            name: kept.name,
        },
        workspace: kept.scope.workspace,
        action: kept.scope.action,
        on: kept.scope.on,
        words: kept.words,
        since_ms: kept.since_ms,
        asked_by: kept.asked_by,
        used_times: kept.used_times,
        last_used_ms: kept.last_used_ms,
        take_back: Call {
            provider: asking::PROVIDER.to_owned(),
            resource: asking::PERMISSIONS.to_owned(),
            action: asking::TAKE_BACK.to_owned(),
            arguments,
        },
    }
}

fn sorted_permissions(entries: &BTreeMap<String, KeptPermission>) -> Permissions {
    let mut kept: Vec<KeptPermission> = entries.values().cloned().collect();
    kept.sort_by(|a, b| a.since_ms.cmp(&b.since_ms).then_with(|| a.id.cmp(&b.id)));
    Permissions {
        permissions: kept.into_iter().map(view).collect(),
    }
}

impl PersonServices {
    pub(super) fn asking(&self) -> &Held {
        &self.inner.asking
    }

    fn asking_store_path(&self, person: &[u8; 32]) -> PathBuf {
        self.person_settings_root(person)
            .join("assistant")
            .join("asking.json")
    }

    fn load_asking_entries(&self, person: &[u8; 32]) -> BTreeMap<String, KeptPermission> {
        let store = self.asking().permissions.read_or_load(
            person,
            &self.asking_store_path(person),
            MAX_STORE_BYTES,
            "asking",
        );
        store
            .permissions
            .into_iter()
            .filter(|(id, k)| {
                is_id(id) && may_grant_lasting(&k.scope) && id_of(&k.scope).as_deref() == Some(id)
            })
            .collect()
    }

    #[must_use]
    pub fn stands(&self, person: &[u8; 32], asked: &Asked) -> Option<String> {
        if !asked.is_named() {
            return None;
        }
        let entries = self.load_asking_entries(person);
        decide_lasting(person, &entries, asked, tilo_clock::unix_now_ms())
    }

    #[must_use]
    pub fn decide_and_spend_asking(
        &self,
        person: &[u8; 32],
        asked: &Asked,
    ) -> Option<AskingDecision> {
        if !asked.is_named() {
            return None;
        }
        let entries = self.load_asking_entries(person);
        self.asking().once.decide_and_spend(
            person,
            Some(&entries),
            asked,
            tilo_clock::unix_now_ms(),
        )
    }

    pub fn grant_once_asking(&self, person: &[u8; 32], scope: Asked) -> Result<(), String> {
        self.asking()
            .once
            .grant_once(person, scope, tilo_clock::unix_now_ms())
    }

    pub fn permission_used(&self, person: &[u8; 32], id: &str) {
        if !is_id(id) {
            return;
        }
        let path = self.asking_store_path(person);
        if let Err(error) = self.asking().permissions.mutate(
            person,
            &path,
            MAX_STORE_BYTES,
            ("asking", ERR_TOO_LARGE),
            |store| {
                let Some(kept) = store.permissions.get_mut(id) else {
                    return Ok(((), false));
                };
                kept.used_times = kept.used_times.saturating_add(1);
                kept.last_used_ms = Some(tilo_clock::unix_now_ms());
                Ok(((), true))
            },
        ) {
            tracing::warn!(%error, "could not record asking permission use");
        }
    }

    pub fn let_always(&self, person: &[u8; 32], allowing: Allowing) -> Result<Permission, String> {
        let Allowing {
            scope,
            name,
            words,
            asked_by,
        } = allowing;
        if !scope.is_named() {
            return Err(NOT_NAMED.to_owned());
        }
        if !may_grant_lasting(&scope) {
            return Err(LASTING_NOT_ALLOWED.to_owned());
        }
        let id = id_of(&scope).ok_or(NOT_NAMED)?;
        let path = self.asking_store_path(person);
        let (kept, _, _) = self.asking().permissions.mutate(
            person,
            &path,
            MAX_STORE_BYTES,
            ("asking", ERR_TOO_LARGE),
            |store| {
                if let Some(existing) = store
                    .permissions
                    .get(&id)
                    .filter(|k| k.scope == scope)
                    .cloned()
                {
                    return Ok((existing, false));
                }
                if store.permissions.len() >= MAX_PERMISSIONS {
                    return Err(TOO_MANY.to_owned());
                }
                let kept = KeptPermission {
                    id: id.clone(),
                    scope,
                    name: worded(&name),
                    words: Words {
                        action: worded(&words.action),
                        on: worded(&words.on),
                        place: worded(&words.place),
                    },
                    since_ms: tilo_clock::unix_now_ms(),
                    asked_by: asked_by.filter(names_a_question),
                    used_times: 0,
                    last_used_ms: None,
                };
                store.permissions.insert(id, kept.clone());
                Ok((kept, true))
            },
        )?;
        Ok(view(kept))
    }

    #[must_use]
    pub fn permissions_of(&self, person: &[u8; 32]) -> Permissions {
        sorted_permissions(&self.load_asking_entries(person))
    }

    pub fn take_back_permission(&self, person: &[u8; 32], id: &str) -> Result<bool, String> {
        if !is_id(id) {
            return Ok(false);
        }
        let path = self.asking_store_path(person);
        let (removed, _, _) = self.asking().permissions.mutate(
            person,
            &path,
            MAX_STORE_BYTES,
            ("asking", ERR_TOO_LARGE),
            |store| {
                let removed = store.permissions.remove(id).is_some();
                Ok((removed, removed))
            },
        )?;
        Ok(removed)
    }

    pub fn note_waiting(&self, workspace: &str, waiting: Vec<(String, Waiting)>) {
        let mut index = self.asking().waiting.0.lock_recover();
        if waiting.is_empty() {
            index.remove(workspace);
        } else {
            index.insert(workspace.to_owned(), waiting);
        }
    }

    #[must_use]
    pub fn waiting_for(&self, person: &[u8; 32]) -> WaitingQuestions {
        let person = hex::encode(person);
        let mut questions: Vec<Waiting> = self
            .asking()
            .waiting
            .0
            .lock_recover()
            .values()
            .flatten()
            .filter(|(asked, _)| *asked == person)
            .map(|(_, w)| w.clone())
            .collect();
        questions.sort_by(|a, b| {
            a.asked_at_ms
                .cmp(&b.asked_at_ms)
                .then_with(|| a.message.cmp(&b.message))
        });
        WaitingQuestions { questions }
    }

    pub(crate) fn asking_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let person = Self::require_person_device(caller, certificate, workspace_id)?.person;
        let address = &request.target.address;
        match (address.resource.as_str(), address.action.as_str()) {
            (asking::PERMISSIONS, asking::LIST) => {
                answer(&Ok::<_, String>(self.permissions_of(&person)))
            }
            (asking::PERMISSIONS, asking::TAKE_BACK) => {
                let taking: TakeBack = argument(request, "the permission to take back")?;
                let left = self
                    .take_back_permission(&person, &taking.permission)
                    .and_then(|stood| {
                        if stood {
                            Ok(self.permissions_of(&person))
                        } else {
                            Err(NONE_STANDS.to_owned())
                        }
                    });
                answer(&left)
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct LocalAsking {
    lasting: Mutex<BTreeMap<[u8; 32], BTreeMap<String, KeptPermission>>>,
    once: EphemeralOnceGrants,
}

#[cfg(test)]
impl LocalAsking {
    pub(crate) fn let_always(
        &self,
        person: &[u8; 32],
        scope: Asked,
        name: &str,
    ) -> Result<String, String> {
        if !scope.is_named() {
            return Err(NOT_NAMED.to_owned());
        }
        if !may_grant_lasting(&scope) {
            return Err(LASTING_NOT_ALLOWED.to_owned());
        }
        let id = id_of(&scope).ok_or_else(|| NOT_NAMED.to_owned())?;
        let kept = KeptPermission {
            id: id.clone(),
            scope,
            name: worded(name),
            words: Words::default(),
            since_ms: tilo_clock::unix_now_ms(),
            asked_by: None,
            used_times: 0,
            last_used_ms: None,
        };
        self.lasting
            .lock_recover()
            .entry(*person)
            .or_default()
            .insert(id.clone(), kept);
        Ok(id)
    }

    pub(crate) fn grant_once(&self, person: &[u8; 32], scope: Asked) -> Result<(), String> {
        self.once
            .grant_once(person, scope, tilo_clock::unix_now_ms())
    }

    pub(crate) fn decide_and_spend(
        &self,
        person: &[u8; 32],
        asked: &Asked,
    ) -> Option<AskingDecision> {
        let lasting = self.lasting.lock_recover();
        self.once.decide_and_spend(
            person,
            lasting.get(person),
            asked,
            tilo_clock::unix_now_ms(),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "in a test an unexpected error is the assertion failure"
    )]

    use super::*;

    fn sample_kept(scope: Asked, since_ms: u64) -> KeptPermission {
        KeptPermission {
            id: id_of(&scope).unwrap(),
            scope,
            name: "Assistant".into(),
            words: Words {
                action: "Send".into(),
                on: "Draft".into(),
                place: "Home".into(),
            },
            since_ms,
            asked_by: None,
            used_times: 0,
            last_used_ms: None,
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated asking policy integration test"
    )]
    fn lasting_rules_scopes_once_grants_and_wildcard_semantics() {
        assert!(
            !may_grant_lasting(&vault_web_call_scope("ws-1", "scout", "deadbeef"))
                && !may_grant_lasting(&egress_once_scope("ws-1", "scout", "deadbeef"))
        );
        assert!(!may_grant_lasting(&make_scope(
            "ws-1",
            "scout",
            tilo_app_id::apps::MAIL,
            "mail.message",
            "send",
            "",
            "d1"
        )));
        for (p, k, a) in [
            (
                workspace_vault::PROVIDER,
                VAULT_ITEM_KIND,
                workspace_vault::FILL_PAGE,
            ),
            (EGRESS_PROVIDER, EGRESS_KIND, EGRESS_READ_ACTION),
            (
                workspace_connections::PROVIDER,
                workspace_connections::CONNECTION_KIND,
                workspace_connections::CALL,
            ),
            (tilo_app_id::apps::MAIL, VAULT_ITEM_KIND, "add-mail"),
            (
                workspace_models::PROVIDER,
                VAULT_ITEM_KIND,
                workspace_models::SET_KEY,
            ),
        ] {
            let mut s = make_scope("ws-1", "scout", p, k, a, "item-1", "https://example.test");
            assert!(may_grant_lasting(&s), "{p}/{a}");
            s.on = None;
            assert!(!may_grant_lasting(&s), "{p}/{a}");
        }
        let use_s = vault_use_scope(
            "ws-1",
            "scout",
            &RemoteActionTarget {
                provider: tilo_app_id::apps::MAIL.to_owned(),
                address: tilo_actions::ActionAddress::new("mail.accounts", "add-mail"),
            },
            "item-1",
            &["smtp://b".into(), "imap://a".into(), "imap://a".into()],
        );
        assert_eq!(
            use_s.on,
            Some(Thing {
                document: "item-1".into(),
                resource: "imap://a,smtp://b".into(),
            })
        );

        let (person, once, fill) = (
            [3; 32],
            EphemeralOnceGrants::default(),
            vault_page_fill_scope("ws-1", "scout", "item-1", "https://example.test"),
        );
        once.grant_once(&person, fill.clone(), 1_000).unwrap();
        assert_eq!(
            once.decide_and_spend(&person, None, &fill, 1_000 + ONCE_TTL_MS),
            None
        );
        once.grant_once(&person, fill.clone(), 2_000).unwrap();
        let kept = sample_kept(fill.clone(), 1_500);
        let lasting = BTreeMap::from([(kept.id.clone(), kept.clone())]);
        assert_eq!(
            once.decide_and_spend(&person, Some(&lasting), &fill, 2_500),
            Some(AskingDecision::Lasting(kept.id))
        );
        assert_eq!(
            once.decide_and_spend(&person, None, &fill, 2_500),
            Some(AskingDecision::Once)
        );
        assert_eq!(once.decide_and_spend(&person, None, &fill, 2_500), None);
        for idx in 0..=MAX_EPHEMERAL_ONCE {
            once.grant_once(
                &person,
                vault_web_call_scope("ws-1", "scout", &format!("d-{idx}")),
                5_000,
            )
            .unwrap();
        }
        assert_eq!(
            once.decide_and_spend(
                &person,
                None,
                &vault_web_call_scope("ws-1", "scout", "d-0"),
                5_000
            ),
            None
        );
        assert_eq!(
            once.decide_and_spend(
                &person,
                None,
                &vault_web_call_scope("ws-1", "scout", &format!("d-{MAX_EPHEMERAL_ONCE}")),
                5_000
            ),
            Some(AskingDecision::Once)
        );

        let spec = make_scope(
            "ws-1",
            "agent-1",
            "app.example",
            "letters.box",
            "send",
            "doc-1",
            "res-a",
        );
        let (wild, other) = (
            Asked {
                on: None,
                ..spec.clone()
            },
            make_scope(
                "ws-1",
                "agent-1",
                "app.example",
                "letters.box",
                "send",
                "doc-1",
                "res-b",
            ),
        );
        let (sk, wk) = (sample_kept(spec.clone(), 100), sample_kept(wild, 200));
        let entries = BTreeMap::from([(sk.id.clone(), sk.clone()), (wk.id.clone(), wk.clone())]);
        assert_eq!(
            (
                decide_lasting(&person, &entries, &spec, 500),
                decide_lasting(&person, &entries, &other, 500)
            ),
            (Some(sk.id), Some(wk.id))
        );
    }
}
