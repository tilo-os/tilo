//! A person's opt-in lookup. Keep no recent-activity database or query cache.
//! Reopen only the selected passages and check their actual revisions when
//! assessing them. Reads use the very caller the manual provider admitted.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::time::Duration;

use collab_types::history::Version;
use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Filter, Order, Query};
use tilo_action_services::workspace_invocations::{self as calls, Invocation, InvocationStatus};
use tilo_actions::remote::person_device_context::{
    ActivityQuery, ContextSearch, ContextSource, SearchHit, truncate_utf8,
};
use tilo_actions::remote::person_initiative::SnapshotObservation;
use tilo_actions::remote::{
    ActionCallError, ResourceAddress, ResourceCopy, ResourceReads, WORKSPACE_INVOCATIONS_PROVIDER,
};
use tilo_app_id::apps::NOTES;
use tilo_person_services::PersonServices;
use tilo_workspace_service::agent_shortcuts::{CHAT, MESSAGE, TASK, TASKS};

use super::actions::{Asked, refused};
use super::manual::VerifiedOwner;
use super::{Initiative, tracker};
use crate::agents::{task_work, triggered, turn_context};

mod published;
use published::exact_records;
pub(super) use published::record;
pub(super) use published::{assignment_offer, wait_for_change};

const NOTE: &str = "tl.so.tilo.notes.Note";
const RECORDS: [(&str, &str); 3] = [(TASKS, TASK), (NOTES, NOTE), (CHAT, MESSAGE)];
const OPTIONAL: Duration = Duration::from_millis(750);
const MAX_ITEMS: usize = 6;
const ITEM_BYTES: usize = 4096 / MAX_ITEMS;

fn stale() -> ActionCallError {
    refused("Review the sources again.".into())
}

struct Candidate {
    rank: u32,
    item: SnapshotObservation,
    links: Links,
}

/// Never put these identities on either wire. Only equality within the
/// reviewed observations is useful, and only after reopening the originals.
#[derive(Default)]
pub(super) struct Links {
    pub subject: Option<String>,
    pub actor: Option<String>,
    pub sequence: Option<String>,
}

impl Candidate {
    /// Bind provenance and the exact displayed projection, including any
    /// truncation, to one person, requesting device and workspace. A digest
    /// grants no read access. Every check starts at the source again.
    fn of(
        asked: &Asked<'_>,
        mut item: SnapshotObservation,
        rank: u32,
        revision: &str,
        offset: usize,
    ) -> Option<Self> {
        if item.reference.as_ref()?.len() > 512 {
            return None;
        }
        item.partial |= item.label.len() > 384 || item.text.len() > ITEM_BYTES;
        item.label = truncate_utf8(&item.label, 384);
        item.text = truncate_utf8(&item.text, ITEM_BYTES);
        let bytes = serde_json::to_vec(&(
            &asked.owner,
            asked.caller.device_public_key()?,
            revision,
            offset,
            &item,
        ))
        .ok()?;
        let hash = blake3::hash(&bytes).to_hex();
        item.id = format!("h_{offset:x}_{}", hash.get(..32)?);
        Some(Self {
            rank,
            item,
            links: Links::default(),
        })
    }
}

#[derive(Clone, Copy)]
enum Wanted<'a> {
    Words(&'a ActivityQuery),
    Resource(&'a str),
    /// An explicit request for starting points, without a window or search terms.
    Recent,
    Reviewed(&'a [&'a SnapshotObservation]),
}

impl Wanted<'_> {
    fn references(self, kind: &str) -> Vec<String> {
        let Self::Reviewed(items) = self else {
            return Vec::new();
        };
        items
            .iter()
            .filter(|item| item.kind == kind)
            .filter_map(|item| item.reference.clone())
            .collect()
    }
}

pub(super) async fn lookup(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    query: &str,
    limit: usize,
) -> Result<Vec<SnapshotObservation>, ActionCallError> {
    let query = query.trim();
    let words;
    let wanted = if query.starts_with("tl:") {
        Wanted::Resource(query)
    } else {
        let Some(parsed) = ActivityQuery::new(query) else {
            return Ok(Vec::new());
        };
        words = parsed;
        Wanted::Words(&words)
    };
    ranked(service, asked, owner, wanted, limit).await
}

pub(super) async fn recent(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
) -> Result<Vec<SnapshotObservation>, ActionCallError> {
    ranked(service, asked, owner, Wanted::Recent, MAX_ITEMS).await
}

async fn ranked(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    wanted: Wanted<'_>,
    limit: usize,
) -> Result<Vec<SnapshotObservation>, ActionCallError> {
    let mut found = collect(service, asked, owner, wanted).await?;
    if matches!(wanted, Wanted::Recent) {
        // Avoid one active project consuming the entire unprompted list.
        // Reserve room for recent attempts alongside still-open assignments.
        found.sort_by_key(|row| Reverse(row.item.at_ms));
        for (index, row) in found
            .iter_mut()
            .filter(|row| row.item.kind == "assignment")
            .enumerate()
        {
            row.rank = if index < MAX_ITEMS / 2 { 2 } else { 0 };
        }
    }
    // Prefer stronger links, then the latest information within each score.
    // Show the selected sequence oldest first. Unknown dates stay unknown.
    found.sort_by_key(|row| Reverse((row.rank, row.item.at_ms)));
    let mut unique = BTreeSet::new();
    let mut items: Vec<_> = found
        .into_iter()
        .map(|row| row.item)
        .filter(|item| unique.insert(item.id.clone()))
        .take(limit.min(MAX_ITEMS))
        .collect();
    items.sort_by_key(|item| (item.at_ms.is_none(), item.at_ms));
    Ok(items)
}

pub(super) async fn validate(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    observations: &[SnapshotObservation],
) -> Result<BTreeMap<String, Links>, ActionCallError> {
    let selected: Vec<_> = observations
        .iter()
        .filter(|item| item.id.starts_with("h_"))
        .collect();
    if selected.is_empty() {
        return Ok(BTreeMap::new());
    }
    let current = collect(service, asked, owner, Wanted::Reviewed(&selected)).await?;
    let mut links = BTreeMap::new();
    for row in current {
        if selected.contains(&&row.item) {
            links.insert(row.item.id, row.links);
        }
    }
    (links.len() == selected.len())
        .then_some(links)
        .ok_or_else(stale)
}

async fn bounded<T>(work: impl Future<Output = Vec<T>>) -> Vec<T> {
    tokio::time::timeout(OPTIONAL, work)
        .await
        .unwrap_or_default()
}

async fn collect(
    service: &Initiative,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    wanted: Wanted<'_>,
) -> Result<Vec<Candidate>, ActionCallError> {
    let workspaces = &service.inner.workspaces;
    let active = || {
        asked.caller.workspace() == Some(asked.owner.0.as_str())
            && asked.caller.user_public_key() == Some(&asked.person)
            && asked
                .caller
                .execution_lease()
                .is_none_or(|lease| lease.is_live())
    };
    if !active() || !turn_context::owns_workspace(workspaces, &asked.person, &asked.owner.0).await {
        return Err(stale());
    }
    let reads = owner.through.resource_reads();
    let people = PersonServices::of(workspaces);
    let (mut found, calls, records) = tokio::join!(
        bounded(synced(&people, asked, wanted)),
        bounded(recent_calls(reads.as_deref(), asked, wanted)),
        resources(reads.as_deref(), asked, owner, wanted),
    );
    if !active() || !turn_context::owns_workspace(workspaces, &asked.person, &asked.owner.0).await {
        return Err(stale());
    }
    found.extend(activity(asked, wanted, &calls, &records));
    found.extend(records);
    Ok(found)
}

fn timestamp(value: &str) -> Option<i64> {
    Some(value.parse::<jiff::Timestamp>().ok()?.as_millisecond())
}

async fn synced(people: &PersonServices, asked: &Asked<'_>, wanted: Wanted<'_>) -> Vec<Candidate> {
    let search = match wanted {
        Wanted::Words(words) => ContextSearch::activity(words.clone(), 24),
        Wanted::Reviewed(_) => {
            let selected = wanted.references("synced");
            if selected.is_empty() {
                return Vec::new();
            }
            ContextSearch::selected(selected)
        }
        Wanted::Resource(_) | Wanted::Recent => return Vec::new(),
    };
    let mut seen = BTreeSet::new();
    people
        .device_activity(asked.person, &asked.owner.0, search)
        .await
        .into_iter()
        // Repeated syncs of one quote add no information. A different
        // title, speaker, date or correction is a different observation.
        .filter(|hit| {
            seen.insert((
                hit.source,
                hit.title.clone(),
                hit.attribution.clone(),
                hit.date_iso.clone(),
                hit.detail.split_whitespace().collect::<Vec<_>>().join(" "),
            ))
        })
        .filter_map(|hit| passage(asked, hit))
        .collect()
}

fn passage(asked: &Asked<'_>, hit: SearchHit) -> Option<Candidate> {
    let mut text = hit.detail;
    // A due date or appointment is not the time the person learned of it.
    // Leave it in the passage, outside the sequence of observed changes.
    let at_ms = match hit.source {
        ContextSource::Calendar | ContextSource::Reminders => None,
        _ => timestamp(&hit.date_iso),
    };
    let date = match hit.source {
        ContextSource::Calendar => "Scheduled",
        ContextSource::Reminders => "Due",
        ContextSource::Notes | ContextSource::Files => "Modified",
        ContextSource::Browsing => "Visited",
        ContextSource::Mail => "Dated",
        ContextSource::Messages => "Message",
        _ => return None,
    };
    if !hit.date_iso.is_empty() {
        text = format!("{date} {}\n{text}", hit.date_iso);
    }
    let label = [
        hit.source.as_str(),
        &hit.device_name,
        &hit.attribution,
        &hit.title,
    ]
    .into_iter()
    .filter(|text| !text.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let item = SnapshotObservation {
        id: String::new(),
        kind: "synced".into(),
        label,
        text,
        partial: hit.partial
            || matches!(
                hit.source,
                ContextSource::Notes
                    | ContextSource::Mail
                    | ContextSource::Messages
                    | ContextSource::Files
            ),
        at_ms,
        reference: Some(hit.reference),
    };
    Candidate::of(asked, item, hit.rank, "", 0)
}

fn address(asked: &Asked<'_>, app: &str, record: &str) -> ResourceAddress {
    ResourceAddress {
        workspace: asked.owner.0.clone(),
        app: app.to_owned(),
        record: record.to_owned(),
    }
}

/// Keep only public operation metadata. The invocation listing can also hold
/// answers, private arguments, prompts and device keys. None are evidence.
async fn recent_calls(
    reads: Option<&dyn ResourceReads>,
    asked: &Asked<'_>,
    wanted: Wanted<'_>,
) -> Vec<Invocation> {
    let Some(reads) = reads else {
        return Vec::new();
    };
    let reviewed = wanted.references("activity");
    if matches!(wanted, Wanted::Reviewed(_)) && reviewed.is_empty() {
        return Vec::new();
    }
    let at = address(asked, WORKSPACE_INVOCATIONS_PROVIDER, calls::RESOURCE);
    let Ok(ResourceCopy::Reading { value, .. }) = reads.read(asked.caller, &at).await else {
        return Vec::new();
    };
    let Ok(page) = serde_json::from_value::<calls::Invocations>(value) else {
        return Vec::new();
    };
    page.items
        .into_iter()
        .take(calls::MOST)
        .filter(|call| {
            call.id.as_ref().is_some_and(|id| !id.is_empty())
                && (!matches!(wanted, Wanted::Recent)
                    || (call.by.kind == "person" && call.by.id.as_deref() == Some(&asked.owner.1)))
                && call.action.as_ref().is_some_and(|action| {
                    !action.starts_with("tilo.initiative#") && !action.starts_with("proposals#")
                })
        })
        .map(|mut call| {
            call.output = None;
            call.asked = None;
            call.executing_device = None;
            call
        })
        .collect()
}

fn activity(
    asked: &Asked<'_>,
    wanted: Wanted<'_>,
    calls: &[Invocation],
    records: &[Candidate],
) -> Vec<Candidate> {
    let mut recent: Vec<_> = calls.iter().collect();
    let reviewed = wanted.references("activity");
    let mut found = Vec::new();
    while let Some(first) = recent.pop() {
        // A later attempt may refer to the previous retry rather than the
        // first failure. Follow only explicit links among *visible* calls.
        let mut group = vec![first];
        let mut next = 0;
        while let Some(&call) = group.get(next) {
            recent.retain(|&other| {
                if related(call, other) {
                    group.push(other);
                    false
                } else {
                    true
                }
            });
            next = next.saturating_add(1);
        }
        group.sort_by_key(|call| (call.started_ms, &call.id));
        let Some(rank) = group
            .iter()
            .filter_map(|call| relevance(call, wanted, &reviewed, records))
            .max()
        else {
            continue;
        };
        // A later retry or undo invalidates a selected failure even when
        // the person chose to send just one event from the sequence.
        let sequence: Vec<_> = group
            .iter()
            .map(|call| {
                (
                    &call.id,
                    call.status,
                    call.ended_ms,
                    &call.retries,
                    &call.action,
                    &call.origin,
                    &call.by.kind,
                    &call.by.id,
                )
            })
            .collect();
        let Ok(revision) = serde_json::to_string(&sequence) else {
            continue;
        };
        let sequence_id = group.first().and_then(|call| call.id.as_deref());
        for call in group {
            // Apply the lookback after computing the revision. A retry of
            // yesterday's attempt must validate against the same chain.
            if matches!(wanted, Wanted::Recent)
                && !(0..=86_400_000).contains(
                    &tilo_clock::unix_now_ms_i64()
                        .saturating_sub(call.ended_ms.unwrap_or(call.started_ms)),
                )
            {
                continue;
            }
            if let Some(mut row) = receipt(asked, call, rank, &revision) {
                row.links.sequence = sequence_id.map(str::to_owned);
                found.push(row);
            }
        }
    }
    found
}

/// A failed operation often has no returned value or client title. The
/// resource it was launched from is still a precise connection to the work.
fn origin_record(origin: &calls::Origin) -> Option<String> {
    let (app, _) = origin.kind.strip_prefix("tl.")?.rsplit_once('.')?;
    tilo_member_types::AppId::is_valid(app).then(|| triggered::published(app, &origin.id))
}

fn addressed(call: &Invocation, resource: &str) -> bool {
    call.action
        .as_deref()
        .and_then(|name| name.rsplit_once('#'))
        .is_some_and(|(target, _)| target == resource)
        || call.made.iter().any(|r| r == resource)
        || call.origin.as_ref().is_some_and(|origin| {
            origin_record(origin).as_deref() == Some(resource) || origin.address() == resource
        })
}

fn relevance(
    call: &Invocation,
    wanted: Wanted<'_>,
    reviewed: &[String],
    records: &[Candidate],
) -> Option<u32> {
    match wanted {
        Wanted::Words(query) => {
            let linked = records
                .iter()
                .filter(|row| {
                    row.item
                        .reference
                        .as_deref()
                        .is_some_and(|source| addressed(call, source))
                })
                .map(|row| row.rank)
                .max();
            linked.or_else(|| {
                query
                    .matching(
                        call.title.as_deref().unwrap_or_default(),
                        call.summary.as_deref().unwrap_or_default(),
                    )
                    .map(|(rank, _)| rank)
            })
        }
        Wanted::Resource(resource) => addressed(call, resource).then_some(u32::MAX),
        Wanted::Recent => Some(1),
        Wanted::Reviewed(_) => reviewed
            .contains(&format!(
                "{WORKSPACE_INVOCATIONS_PROVIDER}/{}",
                call.id.as_deref()?
            ))
            .then_some(0),
    }
}

fn receipt(asked: &Asked<'_>, call: &Invocation, rank: u32, revision: &str) -> Option<Candidate> {
    let actor = match call.by.kind.as_str() {
        "person" if call.by.id.as_deref() == Some(&asked.owner.1) => "You",
        "person" => "Another person",
        "agent" => "An agent",
        "automation" => "An automation",
        _ => return None,
    };
    let status = match call.status {
        InvocationStatus::Running => "running",
        InvocationStatus::Waiting => "waiting",
        InvocationStatus::Ended => "ended successfully, effect unverified",
        InvocationStatus::Failed => "failed or refused",
        InvocationStatus::Cancelled => "cancelled",
        InvocationStatus::Undone => "undone",
    };
    let verb = call.action.as_deref()?.rsplit_once('#')?.1;
    let attempt = if call.retries.is_some() {
        "retried"
    } else {
        "requested"
    };
    let title = call
        .title
        .as_deref()
        .or(call.summary.as_deref())
        .unwrap_or(verb);
    let item = SnapshotObservation {
        id: String::new(),
        kind: "activity".into(),
        label: format!("Workspace · {title}"),
        text: format!("{actor} {attempt} {verb} — {status}."),
        partial: true,
        at_ms: call.ended_ms.or(Some(call.started_ms)).filter(|at| *at > 0),
        reference: Some(format!(
            "{WORKSPACE_INVOCATIONS_PROVIDER}/{}",
            call.id.as_deref()?
        )),
    };
    let mut row = Candidate::of(asked, item, rank, revision, 0)?;
    // The origin is the work that launched this call. A produced resource
    // might be entirely different and must never merge the two identities.
    row.links.subject = call.origin.as_ref().and_then(origin_record).or_else(|| {
        let (target, _) = call.action.as_deref()?.rsplit_once('#')?;
        published::record(target).map(|_| target.to_owned())
    });
    row.links.actor = call
        .by
        .id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| format!("{}:{id}", call.by.kind));
    Some(row)
}

fn related(a: &Invocation, b: &Invocation) -> bool {
    if a.by.kind != b.by.kind || a.by.id.as_deref().is_none_or(str::is_empty) || a.by.id != b.by.id
    {
        return false;
    }
    if a.retries
        .as_ref()
        .is_some_and(|id| Some(id) == b.id.as_ref())
        || b.retries
            .as_ref()
            .is_some_and(|id| Some(id) == a.id.as_ref())
    {
        return true;
    }
    if a.step.as_ref().is_some_and(|step| !step.is_empty()) && a.step == b.step {
        return true;
    }
    a.group
        .as_ref()
        .zip(b.group.as_ref())
        .is_some_and(|(x, y)| {
            !x.id.is_empty()
                && x.id == y.id
                && x.kind == y.kind
                && x.declared_id == y.declared_id
                && (x.kind != "session" || x.declared_id.as_ref().is_some_and(|id| !id.is_empty()))
        })
}

/// Search the store's own index for named resources. Chat text lives in
/// rich content, so inspect only one small page of readable messages.
async fn resources(
    reads: Option<&dyn ResourceReads>,
    asked: &Asked<'_>,
    owner: &VerifiedOwner,
    wanted: Wanted<'_>,
) -> Vec<Candidate> {
    let Some(reads) = reads else {
        return Vec::new();
    };
    // A slow reader of one kind must not discard evidence already obtained
    // from it or hold up the others.
    let known = futures::future::join_all(RECORDS.into_iter().map(|(app, kind)| async move {
        let source = Source {
            reads,
            asked,
            app,
            kind,
        };
        let mut rows = Vec::new();
        let _ = tokio::time::timeout(OPTIONAL, source.find(wanted, &mut rows)).await;
        rows
    }));
    let (known, exact) = tokio::join!(known, exact_records(reads, asked, owner, wanted));
    known.into_iter().flatten().chain(exact).collect()
}

struct Source<'a> {
    reads: &'a dyn ResourceReads,
    asked: &'a Asked<'a>,
    app: &'a str,
    kind: &'a str,
}

impl Source<'_> {
    async fn read(&self, record: &str, command: Command) -> Option<Reply> {
        let at = address(self.asked, self.app, record);
        let reply = self
            .reads
            .store_read(self.asked.caller, &at, serde_json::to_value(command).ok()?)
            .await
            .ok()?;
        serde_json::from_value(reply)
            .inspect_err(|_| {
                // A decoding error may contain private record contents.
                tracing::warn!(
                    kind = self.kind,
                    "snapshot source returned an unexpected record reply"
                );
            })
            .ok()
    }

    async fn find(&self, wanted: Wanted<'_>, rows: &mut Vec<Candidate>) {
        let prefix = triggered::published(self.app, "");
        let mut ids = Vec::new();
        match wanted {
            Wanted::Words(query) => {
                let page = if self.kind == MESSAGE {
                    Query::of(self.kind, 16)
                } else {
                    Query::of(self.kind, 24).filter(Filter::Any(
                        query
                            .words()
                            .iter()
                            .map(|word| Filter::Contains("title".into(), word.clone()))
                            .collect(),
                    ))
                };
                let command = Command::Fields {
                    query: page.order(Order {
                        descending: true,
                        ..Order::by(tilo_resource_store::UPDATED)
                    }),
                    fields: vec!["title".into()],
                };
                let Some(Reply::Page(found)) = self.read("", command).await else {
                    return;
                };
                for (id, fields) in found.resources {
                    if self.kind != TASK
                        || fields
                            .scalar("title")
                            .as_text()
                            .is_some_and(|title| query.matching(title, "").is_some())
                    {
                        ids.push((id, 0));
                    }
                }
            }
            Wanted::Resource(reference) => {
                if let Some(id) = reference.strip_prefix(&prefix) {
                    ids.push((id.to_owned(), 0));
                }
            }
            Wanted::Recent => {
                if self.kind != TASK {
                    return;
                }
                // One index page, with no notes, answers, or task attachments.
                let command = Command::Fields {
                    query: Query::of(TASK, 24).order(Order {
                        descending: true,
                        ..Order::by(tilo_resource_store::UPDATED)
                    }),
                    fields: vec!["assignee".into(), "status".into()],
                };
                let Some(Reply::Page(found)) = self.read("", command).await else {
                    return;
                };
                for (id, fields) in found.resources {
                    let task = task_work::Held::of(id, &fields);
                    if self.ongoing(&task) {
                        ids.push((task.id, 0));
                        if ids.len() == MAX_ITEMS {
                            break;
                        }
                    }
                }
            }
            Wanted::Reviewed(items) => {
                ids.extend(items.iter().filter_map(|item| {
                    let id = item.reference.as_deref()?.strip_prefix(&prefix)?;
                    let start = usize::from_str_radix(item.id.split('_').nth(1)?, 16).ok()?;
                    Some((id.to_owned(), start))
                }));
            }
        }
        for (id, offset) in ids {
            if !id.is_empty()
                && let Some(row) = self.current(&id, wanted, offset).await
            {
                rows.push(row);
            }
        }
    }

    async fn version(&self, id: &str) -> Option<Version> {
        let cmd = Command::VersionEnd {
            kind: self.kind.into(),
            id: id.to_owned(),
            last: true,
        };
        let Reply::Versions(mut versions) = self.read(id, cmd).await? else {
            return None;
        };
        versions.pop().filter(|version| !version.change.is_empty())
    }

    fn ongoing(&self, task: &task_work::Held) -> bool {
        matches!(
            task.status.as_str(),
            "backlog" | "todo" | "in_progress" | "in_review"
        ) && self.assigned_to(task).is_some()
    }

    fn assigned_to(&self, task: &task_work::Held) -> Option<&'static str> {
        let who = tracker::member(&task.assignee)?;
        if who.person_id() == Some(self.asked.owner.1.as_str()) {
            Some("Assigned to you")
        } else if who
            .agent_person()
            .is_some_and(|person| person.as_str() == self.asked.owner.1)
        {
            Some("Assigned to your agent")
        } else {
            None
        }
    }

    async fn assignment(&self, task: &task_work::Held, version: &Version) -> Option<String> {
        let assignment = self.assigned_to(task)?;
        let mut detail = format!("{assignment} · {}", task.status);
        if version.fields.iter().any(|field| field == "status") {
            let command = Command::At {
                kind: TASK.to_owned(),
                id: task.id.clone(),
                change: version.change.clone(),
                after: false,
            };
            if let Some(Reply::At(Some((Some(previous), _)))) = self.read(&task.id, command).await
                && let Some(before) = previous.scalar("status").as_text()
                && before != task.status
            {
                let _ = write!(detail, " (previously {before})");
            }
        }
        if let Some(due) = &task.due {
            let _ = write!(detail, "\nDue {due}");
        }
        Some(detail)
    }

    async fn current(&self, id: &str, wanted: Wanted<'_>, mut offset: usize) -> Option<Candidate> {
        let version = self.version(id).await?;
        let get = Command::Get {
            kind: self.kind.into(),
            id: id.to_owned(),
        };
        let Reply::Resource(Some(fields)) = self.read(id, get).await? else {
            return None;
        };
        let mut title = fields
            .scalar("title")
            .as_text()
            .unwrap_or_default()
            .to_owned();
        let (kind, detail) = if self.kind == TASK {
            let task = task_work::Held::of(id.into(), &fields);
            if matches!(wanted, Wanted::Recent) && !self.ongoing(&task) {
                return None;
            }
            ("assignment", self.assignment(&task, &version).await?)
        } else {
            let content = Command::Content {
                kind: self.kind.into(),
                id: id.to_owned(),
            };
            let Reply::Content(Some(body)) = self.read(id, content).await? else {
                return None;
            };
            let mut text = Vec::new();
            triggered::collect_text(body.get("body")?, &mut text);
            ("resource", text.join("\n"))
        };
        let rank = match wanted {
            Wanted::Words(words) => {
                let matched = words.matching(&title, &detail)?;
                offset = matched.1;
                matched.0
            }
            _ => u32::MAX,
        };
        let mut text = truncate_utf8(detail.get(offset..)?, 512);
        let source = match self.app {
            TASKS => "Tasks",
            NOTES => "Notes",
            _ => "Chat",
        };
        title = if title.is_empty() {
            source.to_owned()
        } else {
            format!("{source} · {title}")
        };
        let stamp = version.stamp.as_ref();
        let origin = stamp.and_then(tilo_actions::stamp::Stamp::invoked_by);
        let who = match origin.as_ref() {
            Some(actor) if actor.person_id() == Some(&self.asked.owner.1) => "you",
            Some(actor) if actor.agent_id().is_some() => "agent",
            Some(_) => "another actor",
            None => "unknown actor",
        };
        if let Some(stamp) = stamp {
            let verb = if stamp.undoes.is_some() {
                "undo"
            } else {
                &stamp.verb
            };
            let _ = write!(text, "\nLast change by {who} · {verb}");
        }
        if self.version(id).await?.change != version.change {
            return None;
        }
        let item = SnapshotObservation {
            id: String::new(),
            kind: kind.into(),
            label: title,
            text,
            partial: true,
            at_ms: stamp.and_then(|s| timestamp(&s.at)),
            reference: Some(triggered::published(self.app, id)),
        };
        Candidate::of(self.asked, item, rank, &version.change, offset)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use collab_types::store::{Cell, Resource};
    use serde_json::{Value, json};
    use tilo_actions::remote::person_device_context::{
        ClearDeviceContext, DeviceContextSections, MailThreadItem, MessageThreadItem, NoteItem,
        SyncDeviceContext,
    };
    use tilo_actions::remote::person_initiative as pi;
    use tilo_actions::remote::{
        Caller, InvokeRequest, ReadingAnswer, ReadsAnswer, ResourceReadRequest, ResourceWake,
        TestProvider,
    };
    use tilo_person_services::model_answers::scripted::Reply as ModelReply;
    use tilo_resource_store::{Stamp, Store};

    use super::super::manual_tests::{answer, ask, device_owner, manual, snapshot_model};
    use super::*;
    use crate::agents::device_turn_tests::scout_on_a_device;

    mod follow_up;

    fn search(route: &Value, query: &str) -> InvokeRequest {
        let input = json!({"route":route, "query":query, "limit":6});
        ask(
            pi::PROPOSALS,
            pi::SNAPSHOT_CONTEXT,
            json!({"lookup":input.to_string()}),
        )
    }

    fn assess(route: &Value, observations: &Value) -> InvokeRequest {
        let input =
            json!({"route":route, "observedAtMs":1000, "request":"", "observations":observations});
        ask(
            pi::PROPOSALS,
            pi::ASSESS,
            json!({"snapshot":input.to_string()}),
        )
    }

    fn scanned() -> SyncDeviceContext {
        SyncDeviceContext {
            device_id: "laptop".into(),
            device_name: "Notebook".into(),
            enabled_sources: vec![ContextSource::Mail, ContextSource::Messages],
            sections: DeviceContextSections {
                notes: Some(vec![NoteItem {
                    title: "Amber aperture".into(),
                    excerpt: "excluded-notes".into(),
                    ..NoteItem::default()
                }]),
                messages: Some(vec![MessageThreadItem {
                    contact_name: "Amber Aperture".into(),
                    recent_snippets: vec!["excluded-unrelated-words".into()],
                    ..MessageThreadItem::default()
                }]),
                mail: Some(vec![
                    MailThreadItem {
                        subject: "Corrections".into(),
                        body: format!(
                            "excluded-old-paragraph {} amber aperture adjusted.",
                            "é語 ".repeat(360)
                        ),
                        date_iso: "2026-03-16T12:30:00+02:00".into(),
                        ..MailThreadItem::default()
                    },
                    MailThreadItem {
                        subject: "Amber aperture".into(),
                        body: "withheld-by-the-person".into(),
                        date_iso: "2026-03-16T13:30:00+02:00".into(),
                        ..MailThreadItem::default()
                    },
                ]),
                ..DeviceContextSections::default()
            },
            ..SyncDeviceContext::default()
        }
    }

    fn check_passages(items: &Value) {
        assert_eq!(items.as_array().unwrap().len(), 2);
        assert!(
            items[1]["text"]
                .as_str()
                .unwrap()
                .contains("withheld-by-the-person")
        );
        assert!(items[0]["text"].as_str().unwrap().contains("adjusted."));
        assert!(!items.to_string().contains("excluded"));
        assert_eq!(items[0]["atMs"], 1_773_657_000_000_i64);
        assert_eq!(items[0]["partial"], true);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reviewed_passages_are_dated_reopened_and_withdrawn_before_assessment() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace, _) = scout_on_a_device(dir.path()).await;
        let ws = host.workspaces();
        let (model, _) = snapshot_model(ws, &workspace).await;
        let broker = Arc::new(TestProvider::new());
        let _service = manual(ws, broker.clone());
        let provider = ws.providers().get(pi::PROVIDER).unwrap();
        let device = &*provider.answers;
        let owner = device_owner(ws, &workspace);
        let root = ws.device_cert().user_public_key;
        let route = &answer(
            device,
            &owner,
            ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({})),
        )
        .await
        .unwrap()["route"];
        let people = PersonServices::of(ws);
        let mut scan = scanned();
        people
            .sync_device_context((&root, Some(&workspace)), scan.clone())
            .await
            .unwrap();
        let first = answer(device, &owner, search(route, "Amber aperture"))
            .await
            .unwrap();
        let items = &first["observations"];
        check_passages(items);
        assert_eq!(
            first,
            answer(device, &owner, search(route, "Amber aperture"))
                .await
                .unwrap()
        );
        assert!(model.asked().is_empty() && broker.asked().is_empty());
        let approved = json!([items[0]]);
        let mut changed = approved.clone();
        changed[0]["text"] = json!("unreviewed-injection");
        let denied = answer(device, &owner, assess(route, &changed))
            .await
            .unwrap_err();
        assert!(!denied.contains("unreviewed-injection"));
        assert!(model.asked().is_empty());

        model.then(ModelReply::text(
            &json!({"result":{
                "state":"The correction was reported.", "evidence":[items[0]["id"]], "goals":[],
                "missing":"", "next":{"kind":"wait","summary":"Wait for verification.",
                                      "target":"", "check":"Verify the correction.", "draft":""}
            }})
            .to_string(),
        ));
        answer(device, &owner, assess(route, &approved))
            .await
            .unwrap();
        let seen = model.asked();
        assert_eq!(seen.len(), 1);
        let user =
            serde_json::to_string(&seen[0].request.messages.last().unwrap().content).unwrap();
        assert!(user.contains("adjusted.") && !user.contains("excluded"));
        assert!(!user.contains("withheld-by-the-person") && !user.contains("assistant.context#"));
        // A change outside the reviewed excerpt must still retire its ID.
        scan.sections.mail.as_mut().unwrap()[0]
            .body
            .insert_str(0, "changed ");
        people
            .sync_device_context((&root, Some(&workspace)), scan)
            .await
            .unwrap();
        assert!(
            answer(device, &owner, assess(route, &approved))
                .await
                .is_err()
        );
        let next = answer(device, &owner, search(route, "Amber aperture"))
            .await
            .unwrap();
        assert_ne!(items[0]["id"], next["observations"][0]["id"]);
        people
            .clear_device_context(
                (&root, Some(&workspace)),
                ClearDeviceContext {
                    device_id: None,
                    source: Some(ContextSource::Mail),
                },
            )
            .await
            .unwrap();
        assert!(
            answer(device, &owner, assess(route, &next["observations"]))
                .await
                .is_err()
        );
        assert_eq!(
            answer(device, &owner, search(route, "Amber aperture"))
                .await
                .unwrap()["observations"],
            json!([])
        );
        assert_eq!(model.asked().len(), 1);
        host.shutdown().await;
    }

    /// A fixture's admitted record reader. The store itself issues the
    /// versions, filters the index and enforces individual reader sets.
    struct History {
        caller: Caller,
        store: Mutex<Store>,
        calls: Mutex<Vec<Invocation>>,
        denied: AtomicBool,
        watch: Mutex<Option<(ResourceAddress, ResourceWake)>>,
        subscribed: tokio::sync::Notify,
    }

    impl ResourceReads for History {
        fn watch<'a>(
            &'a self,
            caller: &'a Caller,
            at: &'a ResourceAddress,
            wake: &'a ResourceWake,
        ) -> ReadsAnswer<'a, ()> {
            Box::pin(async move {
                self.check(caller, at)?;
                *self.watch.lock().unwrap() = Some((at.clone(), wake.clone()));
                self.subscribed.notify_one();
                Ok(())
            })
        }

        fn read<'a>(
            &'a self,
            caller: &'a Caller,
            at: &'a ResourceAddress,
        ) -> ReadsAnswer<'a, ResourceCopy> {
            Box::pin(async move {
                self.check(caller, at)?;
                assert_eq!(at.app, WORKSPACE_INVOCATIONS_PROVIDER);
                Ok(ResourceCopy::reading(
                    json!({"items":*self.calls.lock().unwrap()}),
                    None,
                ))
            })
        }

        fn store_read<'a>(
            &'a self,
            caller: &'a Caller,
            at: &'a ResourceAddress,
            read: Value,
        ) -> ReadsAnswer<'a, Value> {
            Box::pin(async move {
                self.check(caller, at)?;
                let command: Command = serde_json::from_value(read).unwrap();
                assert!(!command.writes());
                let reads =
                    tilo_resource_store::wire::reads_as(caller.acting().person_id().unwrap());
                let reply =
                    tilo_resource_store::wire::read(&self.store.lock().unwrap(), &command, &reads)
                        .unwrap();
                Ok(json!(reply))
            })
        }

        fn answer_read(
            self: Arc<Self>,
            caller: &Caller,
            correlation: u64,
            request: ResourceReadRequest,
        ) -> ReadingAnswer {
            Box::pin(tilo_action_calls::answer_read(
                self,
                caller.clone(),
                correlation,
                request,
            ))
        }
    }

    impl History {
        fn new(caller: &Caller, calls: Vec<Invocation>) -> Arc<Self> {
            Arc::new(Self {
                caller: caller.clone(),
                store: Mutex::new(Store::new(caller.workspace().unwrap())),
                calls: Mutex::new(calls),
                denied: AtomicBool::new(false),
                watch: Mutex::new(None),
                subscribed: tokio::sync::Notify::new(),
            })
        }

        fn check(&self, caller: &Caller, at: &ResourceAddress) -> Result<(), ActionCallError> {
            if self.denied.load(Ordering::Acquire)
                || caller.device_public_key() != self.caller.device_public_key()
                || caller.user_public_key() != self.caller.user_public_key()
                || Some(at.workspace.as_str()) != self.caller.workspace()
            {
                return Err(ActionCallError::NotPermitted);
            }
            Ok(())
        }

        fn task(&self, id: &str, readers: &str, status: &str) {
            let person = self.caller.acting().person_id().unwrap();
            let assigned =
                serde_json::to_string(&tilo_actions::MemberId::parsed_person(person).unwrap())
                    .unwrap();
            self.store
                .lock()
                .unwrap()
                .put(
                    TASK,
                    id,
                    Resource {
                        readers: readers.into(),
                        fields: [
                            ("title".into(), Cell::One("Amber aperture".into())),
                            ("status".into(), Cell::One(status.into())),
                            ("assignee".into(), Cell::One(assigned.into())),
                        ]
                        .into(),
                        ..Resource::default()
                    },
                    &Stamp {
                        verb: "update".into(),
                        invocation: format!("task-{status}"),
                        invoker: person.into(),
                        at: "2026-03-15T11:00:00Z".into(),
                        ..Stamp::default()
                    },
                )
                .unwrap();
        }
    }

    fn history_calls(person: String) -> Vec<Invocation> {
        let failed = Invocation {
            id: Some("first".into()),
            origin: Some(calls::Origin {
                kind: TASK.into(),
                id: "mine".into(),
            }),
            by: calls::InvocationBy {
                kind: "person".into(),
                name: "test".into(),
                id: Some(person),
            },
            started_ms: 100,
            ended_ms: Some(120),
            status: InvocationStatus::Failed,
            action: Some("example#export".into()),
            ..Invocation::default()
        };
        let retry = Invocation {
            id: Some("retry".into()),
            origin: None,
            status: InvocationStatus::Ended,
            retries: failed.id.clone(),
            started_ms: 125,
            ended_ms: Some(150),
            output: Some(json!({"excluded-answer":true})),
            ..failed.clone()
        };
        let unrelated = Invocation {
            id: Some("other".into()),
            title: Some("Amber excluded".into()),
            origin: None,
            started_ms: 145,
            ..failed.clone()
        };
        vec![unrelated, retry, failed]
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn related_receipts_stay_ordered_and_the_assignment_and_grants_are_live() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace, person) = scout_on_a_device(dir.path()).await;
        let ws = host.workspaces();
        let owner = device_owner(ws, &workspace);
        let (model, _) = snapshot_model(ws, &workspace).await;
        let archive = History::new(&owner, history_calls(person));
        archive.task("mine", "*", "in_progress");
        archive.task("private", "another", "excluded");
        let broker = Arc::new(TestProvider::new());
        broker.reading(archive.clone());
        let _service = manual(ws, broker.clone());
        let provider = ws.providers().get(pi::PROVIDER).unwrap();
        let device = &*provider.answers;
        let route = &answer(
            device,
            &owner,
            ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({})),
        )
        .await
        .unwrap()["route"];
        let first = answer(device, &owner, search(route, "amber aperture"))
            .await
            .unwrap();
        let items = &first["observations"];
        assert_eq!(items.as_array().unwrap().len(), 3);
        assert!(!first.to_string().contains("excluded"));
        assert!(items[0]["text"].as_str().unwrap().contains("failed"));
        assert!(
            items[1]["text"]
                .as_str()
                .unwrap()
                .contains("effect unverified")
        );
        assert_eq!(items[2]["kind"], "assignment");
        assert_eq!(items[2]["reference"], "tl:so.tilo.tasks:mine");
        model.then(ModelReply::text(&json!({"result":{
            "state":"An attempt was retried.", "goals":[], "evidence":[items[0]["id"], items[1]["id"]],
            "missing":"", "next":{"kind":"wait","target":"","summary":"Wait for verification.",
            "check":"Check the saved result."}
        }}).to_string()));
        answer(device, &owner, assess(route, items)).await.unwrap();
        let asked = model.asked();
        let [tilo_person_services::model_answers::protocol::Content::Text { text }] =
            &asked[0].request.messages[1].content[..]
        else {
            panic!("text only")
        };
        assert!(!text.contains("so.tilo.tasks:mine") && !text.contains("excluded"));
        let data: Value =
            serde_json::from_str(text.lines().find(|line| line.starts_with('{')).unwrap()).unwrap();
        let events = &data["observations"];
        for key in ["actor", "sequence"] {
            assert!(events[0][key].is_number());
            assert_eq!(events[0][key], events[1][key]);
        }
        assert!(events[0]["subject"].is_number());
        assert_eq!(events[0]["subject"], events[2]["subject"]);
        assert!(
            events[1].get("subject").is_none(),
            "a retry alone cannot prove its target"
        );
        archive.calls.lock().unwrap()[1].status = InvocationStatus::Undone;
        assert!(
            answer(device, &owner, assess(route, &json!([items[0]])))
                .await
                .is_err()
        );
        archive.task("mine", "*", "done");
        assert!(
            answer(device, &owner, assess(route, &json!([items[2]])))
                .await
                .is_err()
        );
        let fresh = answer(device, &owner, search(route, "tl:so.tilo.tasks:mine"))
            .await
            .unwrap();
        assert!(
            fresh["observations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| {
                    item["kind"] == "assignment" && item["text"].as_str().unwrap().contains("done")
                })
        );
        archive.denied.store(true, Ordering::Release);
        assert!(
            answer(device, &owner, assess(route, &fresh["observations"]))
                .await
                .is_err()
        );
        assert_eq!(
            answer(device, &owner, search(route, "amber aperture"))
                .await
                .unwrap()["observations"],
            json!([])
        );
        assert_eq!(model.asked().len(), 1);
        assert!(broker.asked().is_empty());
        host.shutdown().await;
    }
}
