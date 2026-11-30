//! A view someone asked to be shown on a workspace's layout, kept in the layout's own document
//! until a device that holds the layout puts it there.
//!
//! Nothing waits for a window: an action does its work, and the view it attaches is asked for
//! here. A device that holds the layout places it at once (`crate::layout`); one that does not
//! (the device serving the workspace, before the person's page has shown it the layout) writes the
//! ask into the layout's document instead, and the person's page places every view asked of their
//! layout when it holds it: at once, or when it next comes up. Each ask is its own root entry
//! (`asked:<id>`), so asks written by devices that never saw each other's copy of the document
//! merge without one replacing another.

use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjType, ROOT, ReadDoc, ScalarValue, Value};

use crate::ownership::OpenedBy;

/// The prefix of a root key that holds an asked view.
const ASKED: &str = "asked:";
const APP: &str = "app";
const TITLE: &str = "title";
const DOCUMENT: &str = "document";
const PERSON: &str = "person";
const SESSION: &str = "session";
const SESSION_LABEL: &str = "session_label";
const SESSION_TITLE: &str = "session_title";
const SESSION_AGENT: &str = "session_agent";

/// A view asked to be shown on the layout of `person`, the person it is shown to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskedView {
    pub app_id: String,
    pub title: String,
    /// The document the view shows, in the wire spelling pages note their windows' documents in:
    /// empty for the app's primary document.
    pub document: String,
    pub person: String,
    /// The agent session that asked for it, which names the window it opens.
    pub opened_by: Option<OpenedBy>,
}

/// Ask for `view` to be shown, under `id` (one ask per id: asking again replaces it).
///
/// # Errors
///
/// The document refused the write.
pub fn ask(
    doc: &mut AutoCommit,
    id: &str,
    view: &AskedView,
) -> Result<(), automerge::AutomergeError> {
    let entry = doc.put_object(ROOT, format!("{ASKED}{id}"), ObjType::Map)?;
    doc.put(&entry, APP, view.app_id.as_str())?;
    doc.put(&entry, TITLE, view.title.as_str())?;
    doc.put(&entry, DOCUMENT, view.document.as_str())?;
    doc.put(&entry, PERSON, view.person.as_str())?;
    if let Some(opened_by) = &view.opened_by {
        let OpenedBy {
            run: session,
            agent,
            label,
            title,
        } = opened_by;
        doc.put(
            &entry,
            SESSION_AGENT,
            String::from_utf8_lossy(&agent.actor_bytes()).as_ref(),
        )?;
        doc.put(&entry, SESSION, session.as_str())?;
        doc.put(&entry, SESSION_LABEL, label.as_str())?;
        doc.put(&entry, SESSION_TITLE, title.as_str())?;
    }
    Ok(())
}

/// The views asked for in `doc`, each with the id it was asked under.
#[must_use]
pub fn asked(doc: &AutoCommit) -> Vec<(String, AskedView)> {
    doc.keys(ROOT)
        .filter_map(|key| {
            let id = key.strip_prefix(ASKED)?.to_owned();
            let Ok(Some((Value::Object(ObjType::Map), entry))) = doc.get(ROOT, key.as_str()) else {
                return None;
            };
            let text = |field: &str| match doc.get(&entry, field) {
                Ok(Some((Value::Scalar(scalar), _))) => match scalar.as_ref() {
                    ScalarValue::Str(text) => Some(text.to_string()),
                    _ => None,
                },
                _ => None,
            };
            let opened_by = text(SESSION).and_then(|session| {
                Some(OpenedBy {
                    run: session,
                    agent: tilo_member_types::MemberId::of_actor_bytes(
                        text(SESSION_AGENT)?.as_bytes(),
                    )?,
                    label: text(SESSION_LABEL).unwrap_or_default(),
                    title: text(SESSION_TITLE).unwrap_or_default(),
                })
            });
            Some((
                id,
                AskedView {
                    app_id: text(APP)?,
                    title: text(TITLE).unwrap_or_default(),
                    document: text(DOCUMENT).unwrap_or_default(),
                    person: text(PERSON)?,
                    opened_by,
                },
            ))
        })
        .collect()
}
