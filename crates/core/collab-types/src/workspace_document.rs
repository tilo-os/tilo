//! Records that apps keep for the whole workspace, beside their other records.
//! Each kind has one document per workspace, reached on the owner's route.
//!
//! Other apps can join a shared workspace record from their own windows;
//! the workspace's grants on its owner still decide every read and change.

pub use app_fleet::{
    EARLIER_RECORDS, WORKSPACE_DOCUMENTS, WorkspaceDocument,
    derived_record as workspace_document_id,
};

/// The person whose own view of the workspace's layout `record` of `app`, of `kind`, is, when the
/// call `target` is a press on the shell's window: its `act`, as a page's reader signs it, or as
/// a device signs one of its person's presses. The shell is the system's own tilolang, laid out by
/// the system's interpreter, so a press its signer made there is trusted to change their own view
/// of the layout (the window in front, a group's tab) and nothing else of theirs. Whether the
/// signer is that person is the caller's to check.
#[must_use]
pub fn shell_press_view<'a>(
    target: &tilo_actions::remote::RemoteActionTarget,
    (app, kind, record): (&str, &str, &'a str),
) -> Option<&'a str> {
    if !shell_act(target) || own_view_kind(app) != Some(kind) {
        return None;
    }
    app_fleet::person_record(app, record).map(|(_, person)| person)
}

/// Whether `document`, a document of `app`'s records that a workspace's store placed (or the
/// content of one of them), holds people's own views of the layout, and `target` is an act on the shell's window: a sealed
/// change there is one such a press makes, of the view of the document's one reader, which the
/// caller checks is the signer ([`read_by_alone`]). A device without the document's keys reads
/// no more of the change than this.
#[must_use]
pub fn shell_press_view_document(
    target: &tilo_actions::remote::RemoteActionTarget,
    (app, document): (&str, &str),
) -> bool {
    let kind = crate::readers::placed_owner(document)
        .or_else(|| crate::readers::store_content_resource(document).map(|(kind, _)| kind));
    shell_act(target) && kind.is_some_and(|kind| own_view_kind(app) == Some(kind))
}

/// Whether the store document `document` is read by `person` (their root key, hex) alone, as a
/// record only its author reads is placed for them.
#[must_use]
pub fn read_by_alone(document: &str, person: &str) -> bool {
    crate::readers::store_document_readers(document)
        == Some(crate::readers::reader_set_name(person).as_str())
}

/// What a call on a person's own record of the shell does with it ([`shell_own_record_call`]).
/// A page on another member's computer reads the record and authors none of it: what the person
/// changes there, their own devices carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRecordCall {
    /// Reads the record whole.
    Read,
}

impl ShellRecordCall {
    /// The action that names the call, on the record's address.
    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::Read => "own-record.read",
        }
    }
}

/// The workspace whose layout the record `target` names is the shell's record for, and what the
/// call does with it, when `target` is a call of the shell's on a person's own shell record: the
/// record the shell keeps for its person in their own workspace, one for each workspace whose
/// desktop they open ([`crate::record_id::person_document_for_workspace`] of the shell's kind),
/// named exactly by its id. A page a person opens on another member's computer asks for it this
/// way, signed by them, from the devices that keep their own workspace. `None` for any other
/// call, record or kind.
#[must_use]
pub fn shell_own_record_call(
    target: &tilo_actions::remote::RemoteActionTarget,
) -> Option<(uuid::Uuid, ShellRecordCall)> {
    if target.provider != tilo_app_id::apps::SHELL {
        return None;
    }
    let call = [ShellRecordCall::Read]
        .into_iter()
        .find(|call| target.address.action == call.action())?;
    let record = &target.address.resource;
    let workspace = crate::record_id::person_document_context(record)?;
    let kind = format!("tl.{}", tilo_app_id::apps::SHELL);
    (*record == crate::record_id::person_document_for_workspace(&kind, workspace))
        .then_some((workspace, call))
}

/// The desktop and the call, when `target`, signed in `workspace` by a key of `person` (their
/// root key), is the one call a device outside that person's workspace may bring into it: a call
/// on their own shell record ([`shell_own_record_call`]) in their own workspace, never another's.
/// What their browser signs for a page that shows them their desktop on someone else's computer
/// (its script checks the same, `page.mjs`), what that computer carries to their devices, and
/// what those devices let it bring. Whether the page shows that desktop is the browser's to
/// check against the desktop answered.
#[must_use]
pub fn persons_own_shell_record_call(
    person: &[u8; 32],
    workspace: &str,
    target: &tilo_actions::remote::RemoteActionTarget,
) -> Option<(uuid::Uuid, ShellRecordCall)> {
    if workspace != tilo_action_policy::roles::person_workspace_id(person) {
        return None;
    }
    shell_own_record_call(target)
}

/// Whether `target` is an act on the shell's window.
fn shell_act(target: &tilo_actions::remote::RemoteActionTarget) -> bool {
    target.address.resource == tilo_app_id::apps::SHELL && target.address.action == "act"
}

/// The kind of each person's own view of the layout, when `app` keeps them.
fn own_view_kind(app: &str) -> Option<&'static str> {
    let app = tilo_app_id::fleet_id(app);
    WORKSPACE_DOCUMENTS
        .iter()
        .find(|kept| {
            kept.app == app.as_ref() && kept.each_person == Some(app_fleet::PERSON_VIEW_PREFIX)
        })
        .map(|kept| kept.kind)
}

/// The workspace document of `kind`, whichever app keeps it.
#[must_use]
pub fn workspace_document_of_kind(kind: &str) -> Option<&'static WorkspaceDocument> {
    WORKSPACE_DOCUMENTS.iter().find(|known| known.kind == kind)
}

/// The workspace document `app` keeps under `document`, when it is one.
#[must_use]
pub fn workspace_document(app: &str, document: &str) -> Option<&'static WorkspaceDocument> {
    let kind = crate::person_resource_type(document)?;
    WORKSPACE_DOCUMENTS
        .iter()
        .find(|known| known.app == app && known.kind == kind)
}

/// Whether `record` is one person's own record of a kind no declaration names: an id
/// `tilo_action_policy::roles::member_record` derives (a version-8 uuid), which names neither its
/// person nor its kind. Its id names no kind a declaration places and no readers, so no one
/// reads it, no device keeps its keys, and no one writes it.
#[must_use]
pub fn is_person_record(record: &str) -> bool {
    bound_kind(record).is_none() && person_record_id(record).is_some()
}

/// The id of the person's record `record` is or holds, when it is one [`is_person_record`] names:
/// a version-8 uuid, which only `member_record` makes.
fn person_record_id(record: &str) -> Option<&str> {
    record.match_indices("uuid:").find_map(|(at, _)| {
        let id = record.get(at..)?.get(..41)?;
        let uuid = uuid::Uuid::try_parse(id.strip_prefix("uuid:")?).ok()?;
        (uuid.get_version_num() == 8).then_some(id)
    })
}

/// The kind the id `record` is bound to, whatever kind a write names for it: the kind a derived
/// id names, or the kind a fixed id is declared for. `None` for an id that names no kind.
#[must_use]
pub fn bound_kind(record: &str) -> Option<&str> {
    app_fleet::fixed_kind(record).or_else(|| crate::person_resource_type(record))
}

/// Whether records of `kind` are kept under keys of their own from their first write, as the
/// kind's owner declares: its app (`app_fleet::is_sealed`), or the system for a record it keeps.
#[must_use]
pub fn is_sealed_kind(kind: &str) -> bool {
    app_fleet::is_sealed(kind)
        || WORKSPACE_DOCUMENTS
            .iter()
            .any(|kept| kept.sealed && kept.kind == kind)
}

/// The sealed kind of the record `record` of `app`: the package's own record (`""`), kept as the
/// package's kind, or a record whose id is bound to its kind ([`bound_kind`]), when that kind is
/// sealed ([`is_sealed_kind`]). Only the kind decides: an app's name seals nothing.
#[must_use]
pub fn sealed_kind(app: &str, record: &str) -> Option<std::borrow::Cow<'static, str>> {
    if record.is_empty() {
        let kind = app_fleet::package_kind(app);
        return is_sealed_kind(&kind).then_some(std::borrow::Cow::Owned(kind));
    }
    let kind = bound_kind(record)?;
    is_sealed_kind(kind).then(|| std::borrow::Cow::Owned(kind.to_owned()))
}

/// The app whose records say which content the host stopped keeping: the
/// host itself, which keeps them as its own, not an app a person installs.
pub const CONTENT_REFUSAL_APP: &str = "tilo.host";
/// The kind of a record of content a host stopped keeping, with the limit it
/// went over and who can raise it. One record per refused content, keyed by
/// the record that named it and the content's address, so the same refusal
/// lands on the same record after a restart.
pub const CONTENT_REFUSAL_KIND: &str = "content.refusal";

/// The id of the record that says the content `hash` named by `record` of
/// `app` was refused: one per refused content, derived so every host of the
/// workspace writes the same one and a refusal is never made twice.
#[must_use]
pub fn content_refusal_document_id(app: &str, record: &str, hash: &str) -> String {
    let digest = blake3::hash(format!("{app}\0{record}\0{hash}").as_bytes()).to_hex();
    format!(
        "derived:{CONTENT_REFUSAL_KIND}.{}@tab:0000000000000000",
        digest.get(..32).unwrap_or(&digest)
    )
}

/// Whether `document` is the record of one content a host refused.
#[must_use]
pub fn is_content_refusal_document(document: &str) -> bool {
    document
        .strip_prefix("derived:")
        .is_some_and(|rest| rest.starts_with(CONTENT_REFUSAL_KIND))
}

/// Whether `app`'s `record` is decided as the app's own record (`""`), as its declaration says
/// ([`app_fleet::Readers::AppRecord`]).
#[must_use]
pub fn decided_as_app_record(app: &str, record: &str) -> bool {
    app_fleet::declared_record(app, record)
        .is_some_and(|kept| kept.readers == app_fleet::Readers::AppRecord)
}

/// Whether no one reads `app`'s `record`, as its declaration says
/// ([`app_fleet::Readers::NoOne`]): not its person, an owner, a role or a grant.
#[must_use]
pub fn is_unread_record(app: &str, record: &str) -> bool {
    app_fleet::declared_record(app, record)
        .is_some_and(|kept| kept.readers == app_fleet::Readers::NoOne)
}

/// A workspace record that even apps without a declared read of its owner may join.
#[must_use]
pub fn shared_workspace_document(app: &str, document: &str) -> Option<&'static WorkspaceDocument> {
    workspace_document(app, document).filter(|kept| kept.readers != app_fleet::Readers::AppRecord)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writing `workspace` reaches the workspace's own app: its governance and the
    /// records the system keeps for its apps name no second app by it.
    ///
    /// The agents record was kept by an app of its own (`so.tilo.workspace`) beside
    /// the workspace's (`tilo.workspace`), so a caller writing `workspace` — a
    /// server making the stack's own person an administrator — was asked which it
    /// meant.
    #[test]
    fn the_workspaces_own_record_keeps_it_one_app_called_workspace() {
        let own = tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER;
        let listed: Vec<(&str, &str)> = std::iter::once((own, "Workspace"))
            .chain(WORKSPACE_DOCUMENTS.iter().map(|kept| (kept.app, "")))
            .collect();
        assert_eq!(
            tilo_actions::tree::app_meant("workspace", &listed),
            Ok(Some(own.to_owned())),
            "a workspace's own app is the one app `workspace` names"
        );
    }

    #[test]
    fn only_a_listed_document_of_its_owner_is_a_workspace_document() {
        let emoji = workspace_document_id("workspace.emoji");
        assert_eq!(
            workspace_document("tilo.workspace", &emoji).map(|document| document.kind),
            Some("workspace.emoji"),
            "the workspace keeps its emoji for every app of the workspace"
        );
        assert!(
            workspace_document("so.tilo.chat", &emoji).is_none(),
            "Chat, which once kept them, keeps no document of the type"
        );
        let chats = workspace_document_id("tilo.workspace.emoji");
        assert!(
            workspace_document("tilo.workspace", &chats).is_none()
                && workspace_document("so.tilo.chat", &chats).is_none(),
            "the document Chat kept the emoji in is no one's workspace record: its changes, which \
             no device judges now, are never a dependency of the workspace's"
        );
        assert!(
            workspace_document("so.tilo.notes", &emoji).is_none(),
            "another app's document of the type"
        );
        assert!(
            workspace_document("so.tilo.chat", &workspace_document_id("chat.workspace")).is_none()
        );
        let agents = workspace_document_id("tilo.workspace.agent");
        assert_eq!(
            workspace_document("tilo.workspace", &agents).map(|document| document.kind),
            Some("tilo.workspace.agent"),
            "the workspace keeps its agents for every app of the workspace"
        );
        assert!(workspace_document("so.tilo.chat", &agents).is_none());
        assert!(workspace_document("so.tilo.notes", &agents).is_none());
        assert!(workspace_document("so.tilo.chat", "tab:0000000000000000").is_none());
        let personal = workspace_document_id("tilolang.personal");
        assert_eq!(
            workspace_document("tilo.host", &personal).map(|document| document.kind),
            Some("tilolang.personal")
        );
        assert!(
            workspace_document("so.tilo.lang.tasks", &personal).is_none(),
            "one document for every package of the language, not one per package"
        );
    }

    /// An act on the shell's window reaches its signer's own view of the layout, and the store
    /// document their views are placed in, which they alone read: no other record of theirs, and
    /// nothing through another app's act.
    #[test]
    fn a_shell_act_reaches_its_signers_own_view_and_nothing_else() {
        let act = |resource: &str| tilo_actions::remote::RemoteActionTarget {
            provider: resource.to_owned(),
            address: tilo_actions::ActionAddress::new(resource, "act"),
        };
        let (shell, notes) = (act("so.tilo.shell"), act("so.tilo.notes"));
        let desktop = "so.tilo.browser-desktop";
        let view = "view-of-ada";
        assert_eq!(
            shell_press_view(&shell, (desktop, "desktop.person-view", view)),
            Some("ada")
        );
        assert_eq!(
            shell_press_view(&notes, (desktop, "desktop.person-view", view)),
            None
        );
        assert_eq!(
            shell_press_view(&shell, (desktop, "tilo.desktop", view)),
            None
        );
        let placed = format!(
            "{}/desktop.person-view#0",
            crate::readers::reader_set_name("ada")
        );
        assert!(shell_press_view_document(&shell, (desktop, &placed)));
        assert!(!shell_press_view_document(&notes, (desktop, &placed)));
        assert!(!shell_press_view_document(
            &shell,
            (desktop, &placed.replace("person-view", "window-view"))
        ));
        let content = format!(
            "{}/desktop.person-view/{view}~0",
            crate::readers::reader_set_name("ada")
        );
        assert!(shell_press_view_document(&shell, (desktop, &content)));
        assert!(read_by_alone(&content, "ada"));
        assert!(read_by_alone(&placed, "ada"));
        assert!(!read_by_alone(&placed, "bea"));
    }

    /// A person's own call is a read of their shell record for one desktop, in their own
    /// workspace: no other workspace, record, app or action, and no write.
    #[test]
    fn a_persons_own_call_reads_their_shell_record_and_nothing_else() {
        let (bo, ada) = ([11; 32], [21; 32]);
        let own = tilo_action_policy::roles::person_workspace_id(&bo);
        let desktop = uuid::Uuid::from_u128(0x6f1d_3a52);
        let shell = format!("tl.{}", tilo_app_id::apps::SHELL);
        let record = crate::record_id::person_document_for_workspace(&shell, desktop);
        let call =
            |provider: &str, record: &str, action: &str| tilo_actions::remote::RemoteActionTarget {
                provider: provider.to_owned(),
                address: tilo_actions::ActionAddress::new(record, action),
            };
        let read = ShellRecordCall::Read.action();
        assert_eq!(
            persons_own_shell_record_call(
                &bo,
                &own,
                &call(tilo_app_id::apps::SHELL, &record, read)
            ),
            Some((desktop, ShellRecordCall::Read))
        );
        let notes = crate::record_id::person_document_for_workspace("tl.so.tilo.notes", desktop);
        for (what, person, workspace, target) in [
            (
                "another person's key",
                &ada,
                own.as_str(),
                call(tilo_app_id::apps::SHELL, &record, read),
            ),
            (
                "another workspace",
                &bo,
                "0f1e2d3c-4b5a-4978-8695-a4b3c2d1e0f9",
                call(tilo_app_id::apps::SHELL, &record, read),
            ),
            (
                "another record of theirs",
                &bo,
                own.as_str(),
                call(tilo_app_id::apps::SHELL, &notes, read),
            ),
            (
                "another app",
                &bo,
                own.as_str(),
                call("so.tilo.notes", &record, read),
            ),
            (
                "a write of the record",
                &bo,
                own.as_str(),
                call(tilo_app_id::apps::SHELL, &record, "own-record.write"),
            ),
            (
                "the shell's act",
                &bo,
                own.as_str(),
                call(tilo_app_id::apps::SHELL, &record, "act"),
            ),
        ] {
            assert_eq!(
                persons_own_shell_record_call(person, workspace, &target),
                None,
                "{what}"
            );
        }
    }
}
