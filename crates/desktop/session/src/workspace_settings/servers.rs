//! The servers keeping the workspace in front: what the General tab reads of them
//! (`server.list`), and what the person choosing there changes (`server.add`, `server.remove`).
//!
//! The reading and the changes are the workspace's own actions, asked of the device keeping it
//! through the daemon ([`crate::workspace_view::WorkspaceView::ask_holder`]). The session keeps
//! the rows the workspace last answered so the tab shows them on the pass after, and asks again
//! when the workspace moves: a removal that still hands what it keeps on, or one that ended,
//! shows there without the person reopening the sheet.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Map, Value};
use tilo_device_surfaces::workspace_settings as sheet;
use tilo_session_core::desktop::i18n::{t, t_args};

use super::{Feeding, WorkspaceSettingsState, show};

/// One server the workspace keeps, as `server.list` names it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct Keeping {
    /// The server's device key, hex: what removing it names.
    pub(crate) device: String,
    /// What it calls itself, in its own signed address.
    #[serde(default)]
    pub(crate) label: String,
    /// Whether it is the server the workspace was read of, which is let go from another one.
    #[serde(default)]
    pub(crate) here: bool,
    /// Whether a removal of it waits for it to hand what it keeps on to the workspace's other
    /// devices.
    #[serde(default)]
    pub(crate) removing: bool,
}

/// What the workspace last answered of its servers, and what is under way.
#[derive(Default)]
struct Read {
    /// The workspace the rows are of.
    named: Option<String>,
    /// Its servers, or why it answered none.
    rows: Option<Result<Vec<Keeping>, String>>,
    /// The view's revision the rows were read at: a newer one is read again.
    revision: u64,
    /// The workspace a read is under way for, at the revision it was asked at.
    asking: Option<(String, u64)>,
    /// Whether the sheet has drawn what the workspace last answered.
    dirty: bool,
}

/// The workspace's servers as the sheet keeps them: shared with the answers that land, which
/// arrive after the pass that asked.
#[derive(Clone, Default)]
pub(crate) struct Servers(Rc<RefCell<Read>>);

impl Servers {
    /// The rows the workspace `workspace` answered, where they are its and nothing newer is
    /// under way: what the General tab shows.
    pub(crate) fn rows(&self, workspace: Option<&str>) -> Option<Result<Vec<Keeping>, String>> {
        let read = self.0.borrow();
        let rows = read.rows.as_ref()?;
        (read.named.as_deref() == workspace).then(|| rows.clone())
    }

    /// Whether the workspace answered something the sheet has not drawn yet.
    fn fresh(&self) -> bool {
        self.0.borrow().dirty
    }

    /// The sheet has drawn what the workspace last answered.
    fn drawn(&self) {
        self.0.borrow_mut().dirty = false;
    }

    /// A read is under way for `workspace`, at the revision it was asked at.
    fn asking(&self, workspace: &str, revision: u64) -> bool {
        matches!(
            self.0.borrow().asking.as_ref(),
            Some((asked, at)) if asked == workspace && *at >= revision
        )
    }

    /// The rows are `workspace`'s, read at `revision` or later.
    fn read_at(&self, workspace: &str, revision: u64) -> bool {
        let read = self.0.borrow();
        read.named.as_deref() == Some(workspace) && read.revision >= revision
    }

    /// A read of `workspace` was asked at `revision`.
    fn asked(&self, workspace: &str, revision: u64) {
        self.0.borrow_mut().asking = Some((workspace.to_owned(), revision));
    }

    /// Take what the workspace answered of `workspace` at `revision`, for the sheet to draw.
    fn store(&self, workspace: &str, revision: u64, rows: Result<Vec<Keeping>, String>) {
        let mut read = self.0.borrow_mut();
        read.named = Some(workspace.to_owned());
        read.rows = Some(rows);
        read.revision = revision;
        read.asking = None;
        read.dirty = true;
    }

    /// What the workspace answered is old: the next pass reads it again.
    fn forget(&self) {
        let mut read = self.0.borrow_mut();
        read.revision = 0;
        read.asking = None;
        read.dirty = true;
    }
}

/// Read the servers of the workspace in front while the General tab shows them, and show what the
/// workspace answered once it has.
pub(crate) fn refresh(state: &WorkspaceSettingsState, fed: &Feeding<'_>) {
    let tab = state.settings().tab;
    if !state.is_open() || tab != sheet::Tab::General {
        return;
    }
    let Some(view) = fed.view else {
        return;
    };
    let Some(workspace) = front_workspace(fed) else {
        return;
    };
    let named = workspace.to_string();
    let servers = fed.tabs.servers.clone();
    if servers.fresh() {
        show(state, fed, tab, None);
        servers.drawn();
    }
    let revision = view.revision();
    if servers.asking(&named, revision) || servers.read_at(&named, revision) {
        return;
    }
    let Some(asked) = view.ask_holder(
        workspace,
        tilo_workspace_service::workspaces::SERVERS,
        Map::new(),
    ) else {
        return;
    };
    servers.asked(&named, revision);
    let answered_at = view.clone();
    fed.landings
        .then(crate::landing::off_loop(asked), move |answer| {
            servers.store(&named, answered_at.revision(), servers_of(answer));
        });
}

/// Have another server keep the workspace, or one keep it no more: `arguments` as the
/// workspace's action `action` takes them.
pub(crate) fn change(
    state: &WorkspaceSettingsState,
    fed: &Feeding<'_>,
    action: &str,
    arguments: Map<String, Value>,
) {
    let Some(view) = fed.view else {
        return;
    };
    let Some(workspace) = front_workspace(fed) else {
        return;
    };
    let named = workspace.to_string();
    let Some(asked) = view.ask_holder(workspace, action, arguments) else {
        return;
    };
    let servers = fed.tabs.servers.clone();
    let state = state.clone();
    let answered_at = view.clone();
    fed.landings
        .then(crate::landing::off_loop(asked), move |answer| {
            match answer {
                Some(Ok(answer)) => {
                    // What the workspace says of the change, where the rows alone do not tell it:
                    // the person's word taken back with a server, or why a removal waits.
                    let waiting = answer
                        .get("waiting")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(said) = answer.get("said").and_then(Value::as_str) {
                        state.say(said.to_owned(), !waiting);
                    }
                    // A change answers the servers as they now stand: the tab shows them at once,
                    // or says why it cannot read them.
                    servers.store(&named, answered_at.revision(), servers_of(Some(Ok(answer))));
                }
                Some(Err(failure)) => {
                    state.refuse(crate::workspace_people::refusal(&failure.message));
                    servers.forget();
                }
                None => {
                    state.refuse(crate::workspace_people::refusal(&t(
                        "workspace-settings-servers-unavailable",
                    )));
                    servers.forget();
                }
            }
        });
}

/// The servers an answer of a server action names, or why it names none.
fn servers_of(
    answer: Option<Result<Value, tilo_actions::ActionFailure>>,
) -> Result<Vec<Keeping>, String> {
    let answer = match answer {
        Some(Ok(answer)) => answer,
        Some(Err(failure)) => return Err(failure.message),
        None => return Err(t("workspace-settings-servers-unavailable")),
    };
    let rows = answer
        .get("servers")
        .ok_or_else(|| t("workspace-settings-servers-unavailable"))?;
    serde_json::from_value(rows.clone()).map_err(|error| {
        tracing::warn!(%error, "the workspace's servers do not read");
        t("workspace-settings-servers-unavailable")
    })
}

/// The servers the General tab shows of the workspace in front, as the person words them.
pub(crate) fn pane(read: Result<Vec<Keeping>, String>) -> sheet::Servers {
    let mut pane = sheet::Servers {
        group: sheet::Group {
            title: t("workspace-settings-servers-title"),
            description: t("workspace-settings-servers-description"),
        },
        host_label: t("workspace-settings-servers-origin-label"),
        add_label: t("workspace-settings-servers-add"),
        remove_label: t("workspace-settings-servers-remove"),
        remove_now_label: t("workspace-settings-servers-remove-now"),
        remove_now_note: t("workspace-settings-servers-remove-now-note"),
        refused: None,
        rows: Vec::new(),
    };
    match read {
        Ok(rows) => pane.rows = rows.into_iter().map(row).collect(),
        Err(reason) => pane.refused = Some(reason),
    }
    pane
}

/// One server's row, saying what state it is in.
fn row(server: Keeping) -> sheet::WorkspaceServer {
    let label = server.label.trim();
    let label = if label.is_empty() {
        t("workspace-settings-servers-unnamed")
    } else {
        label.to_owned()
    };
    let note = if server.removing {
        t_args(
            "workspace-settings-servers-waiting",
            &[("server", label.as_str().into())],
        )
    } else if server.here {
        t("workspace-settings-servers-here")
    } else {
        t("workspace-settings-servers-connected-note")
    };
    sheet::WorkspaceServer {
        key: server.device,
        label,
        here: server.here,
        note: Some(note),
        removing: server.removing,
    }
}

/// The workspace in front, by its id.
fn front_workspace(fed: &Feeding<'_>) -> Option<tilo_desktop_model::WorkspaceId> {
    fed.handle.read(|tree| {
        tree.active_workspace()
            .map(tilo_desktop_model::Workspace::id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The workspace's answer naming `rows` as its servers.
    fn answer(rows: &Value) -> Value {
        serde_json::json!({ "workspace": "w", "servers": rows, "copies": {} })
    }

    #[test]
    fn a_rows_removing_is_read_where_the_workspace_says_it() {
        let rows = servers_of(Some(Ok(answer(&serde_json::json!([
            { "device": "aa", "label": "relay.example", "here": false, "removing": true },
        ])))))
        .expect("the answer reads");
        assert_eq!(
            rows,
            vec![Keeping {
                device: "aa".into(),
                label: "relay.example".into(),
                here: false,
                removing: true,
            }]
        );
    }

    /// A workspace that says nothing of a removal's waiting reads as none: an older device's
    /// answer leaves the row as it was.
    #[test]
    fn a_row_without_removing_is_a_server_that_stays() {
        let rows = servers_of(Some(Ok(answer(&serde_json::json!([
            { "device": "bb", "label": "keep.example", "here": true },
        ])))))
        .expect("the answer reads");
        assert!(!rows[0].removing);
    }

    /// The words the tab shows of each state name the server where they must.
    #[test]
    fn each_row_says_its_state() {
        let pane = pane(Ok(vec![
            Keeping {
                device: "aa".into(),
                label: "relay.example".into(),
                here: true,
                removing: false,
            },
            Keeping {
                device: "bb".into(),
                label: "keep.example".into(),
                here: false,
                removing: false,
            },
            Keeping {
                device: "cc".into(),
                label: "parting.example".into(),
                here: false,
                removing: true,
            },
        ]));
        assert_eq!(pane.rows[0].note.as_deref(), Some("This server"));
        assert_eq!(pane.rows[1].note.as_deref(), Some("Connected"));
        assert_eq!(
            pane.rows[2].note.as_deref(),
            Some("Waiting for parting.example to hand on what it keeps")
        );
        assert!(pane.rows[2].removing);
        assert!(pane.refused.is_none());
    }

    /// A workspace that refuses the read says why, with no rows and no field that could only be
    /// refused.
    #[test]
    fn a_refused_read_says_why() {
        let pane = pane(Err("only a device of the owner's changes this".into()));
        assert_eq!(
            pane.refused.as_deref(),
            Some("only a device of the owner's changes this")
        );
        assert!(pane.rows.is_empty());
    }
}
