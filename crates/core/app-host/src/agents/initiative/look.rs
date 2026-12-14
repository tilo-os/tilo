//! Zero-model workspace change and due-task gathering for a look-round.

use std::collections::{BTreeMap, BTreeSet};

use automerge::{AutoCommit, ChangeHash};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tilo_actions::remote::person_initiative::Found;
use tilo_person_services::PersonServices;
use tilo_workspace_service::agent_shortcuts::CHAT;
use tilo_workspace_service::workspaces::Workspaces;

use super::{screening, tracker};

const DUE_WITHIN_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_NAMED: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Seen {
    looked: bool,
    documents: BTreeMap<String, Vec<String>>,
    mail_seq: u64,
    due: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Own {
    pub person: String,
    pub assistant: Option<String>,
    pub event: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Gathered {
    pub found: Found,
    pub findings: Value,
    pub batch: screening::LookBatch,
    pub formatted: screening::FormattedChanges,
    pub seen: Seen,
}

pub(super) async fn gather(
    workspaces: &Workspaces,
    workspace: &str,
    own: &Own,
    seen: &Seen,
    now_ms: i64,
) -> Result<Gathered, String> {
    let routes = workspaces
        .workspace_document_routes(workspace)
        .await
        .map_err(|e| e.to_string())?;
    let mut next = Seen {
        looked: true,
        documents: seen.documents.clone(),
        mail_seq: seen.mail_seq,
        due: BTreeSet::new(),
    };
    let mut found = Found::default();
    let (mut changed, mut due, mut change_lines, mut due_lines) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let roster = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
    for (app, document) in routes {
        if app == CHAT && document == roster {
            continue;
        }
        let Ok(Some(bytes)) = workspaces
            .resource_document(workspace, &app, &document)
            .await
        else {
            continue;
        };
        let Ok(mut doc) = AutoCommit::load(&bytes) else {
            continue;
        };
        let heads: Vec<String> = doc.get_heads().iter().map(ToString::to_string).collect();
        let key = format!("{app}/{document}");
        let since = match seen.documents.get(&key) {
            Some(s) => Some(s.as_slice()),
            None if seen.looked => Some([].as_slice()),
            None => None,
        };
        if let Some(since) = since.filter(|s| *s != heads.as_slice()) {
            let (named, lines) = changes_in((&app, &document), &mut doc, since);
            change_lines.extend(lines);
            if let Some(named) = named {
                found.changed = found.changed.saturating_add(1);
                if changed.len() < MAX_NAMED {
                    changed.push(named);
                }
            }
        }
        next.documents.insert(key, heads);
    }

    let person =
        super::store::person_of(&own.person).map_err(|_| "the look-round has no known owner")?;
    let (_, zone) = PersonServices::of(workspaces).person_day_and_zone_in(&person, Some(workspace));
    let filed = tracker::issues(workspaces, workspace).await?;
    tasks_in(
        &filed,
        own,
        seen,
        (now_ms, &zone),
        &mut found,
        &mut due,
        &mut due_lines,
        &mut next,
    );

    let batch = screening::LookBatch {
        workspace: workspace.to_owned(),
        at_ms: now_ms,
        changes: change_lines,
        incoming_mail_count: found.came_in,
        mail_snippets: Vec::new(),
        due_tasks: due_lines,
        ..screening::LookBatch::default()
    };
    let formatted = screening::format_look_material(
        &batch,
        screening::DEFAULT_MAX_LINES,
        screening::DEFAULT_MAX_MATERIAL_CHARS,
    );
    let findings = json!({
        "cameIn": { "mail": found.came_in },
        "changed": { "documents": found.changed, "named": changed },
        "due": { "tasks": found.due, "named": due },
        "open": { "tasks": found.open },
    });
    Ok(Gathered {
        found,
        findings,
        batch,
        formatted,
        seen: next,
    })
}

fn changes_in(
    (app, document): (&str, &str),
    doc: &mut AutoCommit,
    since: &[String],
) -> (Option<Value>, Vec<screening::ChangeLine>) {
    let kind = collaboration::resource::identity(doc)
        .map(|c| c.kind.as_str().to_owned())
        .unwrap_or_default();
    let hashes: Vec<ChangeHash> = since
        .iter()
        .filter_map(|s| match s.parse::<ChangeHash>() {
            Ok(hash) => Some(hash),
            Err(error) => {
                tracing::warn!(%error, "ignoring invalid change hash in initiative cursor");
                None
            }
        })
        .collect();
    let changes = doc.get_changes(&hashes);
    let mut lines = Vec::with_capacity(changes.len().min(16));
    for change in changes.iter().take(16) {
        let verb = change
            .message()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or("updated");
        let item = if kind.is_empty() {
            document
        } else {
            kind.as_str()
        };
        lines.push(screening::ChangeLine::new(
            "someone", verb, app, item, None, None,
        ));
    }
    let relevant = lines.len();
    let named = (relevant > 0).then(|| {
        json!({
            "app": app,
            "document": document,
            "kind": kind,
            "changes": relevant,
        })
    });
    (named, lines)
}

fn due_at(
    task: &crate::agents::task_work::Held,
    zone: &jiff::tz::TimeZone,
) -> Result<Option<i64>, jiff::Error> {
    if let Some(at) = &task.at {
        // A timestamp with an offset already identifies an instant. A local
        // date and time needs the person's time zone.
        let instant = at.parse::<jiff::Timestamp>().or_else(|_| {
            let time = at.parse::<jiff::civil::DateTime>()?;
            time.to_zoned(zone.clone()).map(|zoned| zoned.timestamp())
        })?;
        return Ok(Some(instant.as_millisecond()));
    }
    // A date without a time is not overdue the moment its day starts.
    let Some(day) = &task.due else {
        return Ok(None);
    };
    let local = day
        .parse::<jiff::civil::Date>()?
        .at(23, 59, 59, 999_000_000);
    Ok(Some(
        local.to_zoned(zone.clone())?.timestamp().as_millisecond(),
    ))
}

fn tasks_in(
    issues: &[crate::agents::task_work::Held],
    own: &Own,
    seen: &Seen,
    (now_ms, zone): (i64, &jiff::tz::TimeZone),
    found: &mut Found,
    due: &mut Vec<Value>,
    due_lines: &mut Vec<screening::DueTaskLine>,
    next: &mut Seen,
) {
    let agent_member = own
        .assistant
        .as_deref()
        .map(|a| tilo_actions::MemberId::agent(a, &own.person));
    for issue in issues {
        if matches!(issue.status.as_str(), "done" | "cancelled") {
            continue;
        }
        let assigned_to_us = tracker::member(&issue.assignee).is_some_and(|a| {
            a.person_id() == Some(own.person.as_str()) || agent_member.as_ref() == Some(&a)
        });
        if assigned_to_us {
            found.open = found.open.saturating_add(1);
        }
        let due_ms = match due_at(issue, zone) {
            Ok(Some(time)) if time <= now_ms.saturating_add(DUE_WITHIN_MS) => time,
            Ok(_) => continue,
            Err(error) => {
                tracing::warn!(%error, "could not check a task's due date");
                continue;
            }
        };
        let said = format!("{}@{due_ms}", issue.id);
        if seen.looked && !seen.due.contains(&said) {
            found.due = found.due.saturating_add(1);
            due_lines.push(screening::DueTaskLine {
                title: issue.title.clone(),
                overdue: due_ms < now_ms,
            });
            if due.len() < MAX_NAMED {
                due.push(json!({
                    "issue": issue.address(),
                    "number": issue.number,
                    "title": issue.title,
                    "dueMs": due_ms,
                    "overdue": due_ms < now_ms,
                }));
            }
        }
        next.due.insert(said);
    }
}

#[test]
fn a_due_time_respects_its_offset_and_a_date_runs_to_the_local_days_end() {
    use crate::agents::task_work::Held;
    let berlin = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
    let mut task = Held::default();
    assert_eq!(due_at(&task, &berlin).unwrap(), None);
    task.due = Some("2026-07-14".into());
    let millis = |text: &str| Some(text.parse::<jiff::Timestamp>().unwrap().as_millisecond());
    assert_eq!(
        due_at(&task, &berlin).unwrap(),
        millis("2026-07-14T21:59:59.999Z")
    );
    task.at = Some("2026-07-14T11:00:00".into());
    assert_eq!(
        due_at(&task, &berlin).unwrap(),
        millis("2026-07-14T09:00:00Z")
    );
    task.at = Some("2026-07-14T11:00:00-03:00".into());
    assert_eq!(
        due_at(&task, &berlin).unwrap(),
        millis("2026-07-14T14:00:00Z")
    );
    task.at = Some("no time".into());
    assert!(due_at(&task, &berlin).is_err());
}
