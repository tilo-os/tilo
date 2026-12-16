//! Presets: named grant sets. Roles are the built-in presets on a workspace; an
//! agent's default delegation and the foreign-device bound are presets too.

use serde::{Deserialize, Serialize};

use crate::{Answer, Authority, Context, Grant, GrantId, Grantee, Level, Role, TreePath, Verdict};
use tilo_action_types::{KindSet, Lifetime};

/// The id of `person`'s record of `kind`: a version-8 uuid derived from both, the same on every
/// device of theirs, naming neither. `None` when `person` is not a person id (the lowercase hex
/// of their user root key).
#[must_use]
pub fn member_record(kind: &str, person: &str) -> Option<String> {
    let mut root = [0; 32];
    hex::decode_to_slice(person, &mut root).ok()?;
    let mut hasher = blake3::Hasher::new_derive_key("tilo own record v1");
    hasher.update(&root);
    hasher.update(kind.as_bytes());
    let mut bytes = [0; 16];
    for (byte, derived) in bytes.iter_mut().zip(hasher.finalize().as_bytes()) {
        *byte = *derived;
    }
    Some(format!(
        "uuid:{}",
        uuid::Builder::from_custom_bytes(bytes).into_uuid()
    ))
}

/// The id of the workspace of the person whose root is `person`: the same on each of their
/// devices, so none has to be told it. It is an ordinary workspace whose only member is the
/// person: it holds what is theirs alone, their servers, devices, workspace list and the settings
/// that follow them, and decides the changes of those records.
///
/// This is the one derivation of it: the daemon founding the workspace, the session reading it as
/// the person's own and an app window's identity ask for it here, so no two of them ask for
/// different workspaces. A files daemon's mount asks the device daemon which workspace it serves,
/// rather than deriving one.
#[must_use]
pub fn person_workspace(person: &[u8; 32]) -> uuid::Uuid {
    // The domain names the workspace's first use, the person's servers; the
    // ids of the workspaces already founded follow from it.
    let hash = blake3::Hasher::new()
        .update(b"tilo admin workspace v1\0")
        .update(person)
        .finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// [`person_workspace`] as the text a workspace id is written in.
#[must_use]
pub fn person_workspace_id(person: &[u8; 32]) -> String {
    person_workspace(person).to_string()
}

/// [`person_workspace_id`] of the person `person` names (the lowercase hex of their user root
/// key); `None` when it is not a person id.
#[must_use]
pub fn workspace_of_person(person: &str) -> Option<String> {
    let mut root = [0; 32];
    hex::decode_to_slice(person, &mut root).ok()?;
    Some(person_workspace_id(&root))
}

/// Whether `workspace` is [`workspace_of_person`] of `person`, asked without writing either out:
/// every write to a workspace asks it.
#[must_use]
pub fn is_workspace_of_person(workspace: &str, person: &str) -> bool {
    let mut root = [0; 32];
    let mut own = [0; uuid::fmt::Hyphenated::LENGTH];
    hex::decode_to_slice(person, &mut root).is_ok()
        && person_workspace(&root).hyphenated().encode_lower(&mut own) == workspace
}

/// Whether `node` is a device's settings resource: the settings app's
/// `devices/<device>/settings/<name>` (`settings_store::placement`), kept in that device's person's
/// own workspace. A device's settings are its owner's, so neither the workspace's ownership nor
/// its role presets reach another person's device; only the person whose own workspace this is,
/// or someone they granted there, writes them.
#[must_use]
pub fn is_device_settings(node: &TreePath) -> bool {
    node.id_at(Level::App) == Some(tilo_app_id::apps::SETTINGS)
        && node.id_at(Level::Resource).is_some_and(|resource| {
            resource
                .strip_prefix("devices/")
                .and_then(|device| device.split_once("/settings/"))
                .is_some_and(|(device, name)| !device.is_empty() && !name.is_empty())
        })
}

/// The kind `app`'s record `resource` (of `resource_kind`) is decided at when its declaration
/// decides it as the app's own record ([`app_fleet::Readers::AppRecord`]): the app's package kind,
/// whose record it moved out of. `None` for every other record, decided at its own kind and id.
#[must_use]
pub fn app_record_kind(app: &str, resource_kind: &str, resource: &str) -> Option<String> {
    app_fleet::declared_record(app, resource)
        .or_else(|| {
            app_fleet::declared_record(app, &app_fleet::derived_record(resource_kind))
                .filter(|_| resource == resource_kind)
        })
        .is_some_and(|kept| kept.readers == app_fleet::Readers::AppRecord)
        .then(|| app_fleet::package_kind(app))
}

/// Whether `node` is in a record no one reads, as its declaration says
/// ([`app_fleet::Readers::NoOne`]).
pub(crate) fn in_unread_record(node: &TreePath) -> bool {
    node.id_at(Level::App)
        .zip(node.id_at(Level::Resource))
        .and_then(|(app, record)| app_fleet::declared_record(app, record))
        .is_some_and(|kept| kept.readers == app_fleet::Readers::NoOne)
}

/// The kind id of the workspace's own resource. Its actions are the workspace's
/// governance: membership, roles, grants and settings.
pub const WORKSPACE_KIND: &str = "tilo.workspace";

/// The field holding comments, wherever a model keeps them. The Commenter
/// preset covers it at any depth, so field edits and verbs published on it are
/// what a commenter may do.
pub const COMMENTS_FIELD: &str = "comments";

/// The app that holds what the workspace's people say about its resources: a comment on a task, a
/// note or a mail is one of its records, made from what it is about, not a field of that
/// resource. Writing there is commenting, so the Commenter preset covers it as it covers
/// [`COMMENTS_FIELD`]; who may edit or delete a comment once it is said is the app's own rule
/// (only its author).
pub const DISCUSSION_APP: &str = "so.tilo.lang.discussion";

/// The system's record of what a workspace's members ask it to take in: a record of another
/// workspace someone who may not write it here offers, for whoever may write its kind to take in
/// or turn down.
pub const OFFERS_APP: &str = "so.tilo.offers";

/// The kind of [`OFFERS_APP`]'s one record in each workspace.
pub const OFFERS_KIND: &str = "tilo.workspace.offers";

/// The verb that answers an offer in [`OFFERS_APP`]'s record: taking it in or turning it down,
/// which only whoever may write the workspace does. Every other write there (offering, taking
/// one's own offer back or out, which the record checks is theirs) is every member's.
pub const ANSWER_OFFER_VERB: &str = "answer-offer";

/// Where offering a workspace a record is judged: [`OFFERS_APP`]'s record, and below it.
#[must_use]
pub fn offering(workspace: &str) -> TreePath {
    TreePath::workspace(workspace).app(OFFERS_APP)
}

/// Where answering an offer is judged: [`ANSWER_OFFER_VERB`] on [`OFFERS_APP`]'s record, at
/// whatever depth a call names it.
#[must_use]
pub fn answering_offers(workspace: &str) -> TreePath {
    offering(workspace).rest().action(ANSWER_OFFER_VERB)
}

/// The field holding reactions, wherever a model keeps them
/// (`tilo_resource::Reactions`). Reacting is commenting's smallest form, so
/// the Commenter preset covers it at any depth too.
pub const REACTIONS_FIELD: &str = "reactions";

/// The field node every app's moderation actions sit under (acting on other
/// people's content: removing their message, locking a channel). One rule on
/// it covers every app's moderation, so presets need no list of verbs.
pub const MODERATION_FIELD: &str = "moderation";

/// The workspace's governance actions.
pub mod governance {
    /// Let someone in, at most at the role the one letting them in holds: directly, or by an
    /// invitation, which is letting them in put off until they redeem it.
    pub const ADD_MEMBER: &str = "add-member";
    /// Remove a member. The owner cannot be removed.
    pub const REMOVE_MEMBER: &str = "remove-member";
    /// Change a member's role.
    pub const SET_ROLE: &str = "set-role";
    /// Add a grant.
    pub const GRANT: &str = "grant";
    /// Revoke a grant.
    pub const REVOKE: &str = "revoke";
    /// Change the workspace's settings.
    pub const SETTINGS: &str = "settings";
    /// Rename the workspace. Its name is governance every list of it reads,
    /// so the owner and the moderators decide it, as they decide whether it
    /// exists: a name is what people find it by.
    pub const RENAME: &str = "rename";
    /// Remove a member and keep them out until unbanned: a removal plus the
    /// `block:<person>` Deny.
    pub const BAN: &str = "ban";
    /// Lift a ban: revoke the person's `block:<person>` Deny.
    pub const UNBAN: &str = "unban";
    /// Stop a member changing anything until a time: the expiring
    /// `restrict:<person>` Deny. They keep reading the workspace.
    pub const RESTRICT: &str = "restrict";
    /// Lift a restriction before it lapses.
    pub const UNRESTRICT: &str = "unrestrict";
    /// Replace the workspace's history with a checkpoint.
    pub const COMPACT: &str = "compact";
    /// Remove an earlier change from the workspace's history.
    pub const REDACT: &str = "redact";

    /// Choose the version of an app every member of the workspace runs: a
    /// registry release, or a developer's own signed build. Every member's
    /// desktop is to run it, and changes made with another version wait
    /// until their author runs this one.
    pub const INSTALL_APP: &str = "install-app";
    /// Start, end, restart or moderate one of the workspace's calls. A call is
    /// workspace governance (who may speak, who is denied), so no preset below
    /// the owner's holds it: the owner, and members the workspace grants it, run
    /// calls, and any member joins an active one.
    pub const CALL: &str = "call";
    /// Hand the workspace to another person, who becomes its owner. The owner
    /// alone does it ([`crate::Refusal::OwnershipByOwner`]); it is no action a
    /// grant gives, so it is not among [`ALL`].
    pub const TRANSFER_OWNERSHIP: &str = "transfer-ownership";
    /// Come into the workspace by accepting an invitation: the change the
    /// person's own device writes, which the invitation authorizes. Nobody
    /// is granted it, so it is not among [`ALL`]; it names the change for
    /// whoever reads the workspace's members.
    pub const JOIN: &str = "join";
    /// Say whether one device runs a person's own work in the workspace (their shortcuts, their
    /// agents' turns, the calls their other devices offload). Each person says it of their own
    /// work, and nobody of anyone else's: nobody is granted it, so it is not among [`ALL`].
    pub const SET_DEVICE_WORK: &str = "set-device-work";
    /// Let an app's program keep one of the person's own connections for them, acting as them
    /// through the app. Each person hands over their own connections, and nobody anyone else's:
    /// nobody is granted it, so it is not among [`ALL`].
    pub const DELEGATE: &str = "delegate-connection";

    pub const ALL: [&str; 15] = [
        ADD_MEMBER,
        REMOVE_MEMBER,
        BAN,
        UNBAN,
        RESTRICT,
        UNRESTRICT,
        SET_ROLE,
        GRANT,
        REVOKE,
        SETTINGS,
        RENAME,
        COMPACT,
        REDACT,
        INSTALL_APP,
        CALL,
    ];

    /// Whether `action` exercises authority over the workspace or others in it. The
    /// person's own grants must allow it: an Ask there is no authority the
    /// person's confirmation could supply.
    #[must_use]
    pub fn is_privileged(action: &str) -> bool {
        action == INSTALL_APP
    }
}

/// The kind of every governance action. Changing who may do what reaches
/// beyond the document — it decides what other people see and do — so an
/// agent's default asks before it, and the wire never lets one through on an
/// answer that would need asking.
pub const GOVERNANCE_KIND: tilo_action_types::ActionKind = tilo_action_types::ActionKind::Outside;

/// The workspace's own resource: `workspace:<id>/kind:tilo.workspace`.
#[must_use]
pub fn workspace_resource(workspace: &str) -> TreePath {
    TreePath::workspace(workspace).kind(WORKSPACE_KIND)
}

/// The node of assigning the named grant set `name` in `workspace`: a grant on
/// it lets someone assign that one set, and nothing else of the workspace.
#[must_use]
pub fn preset_assign_node(workspace: &str, name: &str) -> TreePath {
    workspace_resource(workspace)
        .field("presets")
        .item(name.trim().to_lowercase())
        .action("assign")
}

/// The verdict on `actor` assigning the saved grant set `set` in `workspace`:
/// a grant on the set's assign node allows that set alone, and otherwise the
/// workspace's grant action decides for every set, since assigning a set is
/// granting what it holds.
#[must_use]
pub fn assign_preset_verdict<'g>(
    actor: &Authority<'g>,
    workspace: &str,
    set: &str,
    cx: &Context<'_>,
) -> Verdict<'g> {
    let on_set = actor.decide(&preset_assign_node(workspace, set), GOVERNANCE_KIND, cx);
    if on_set.answer == Answer::Allow {
        return on_set;
    }
    actor.decide(
        &governance_action(workspace, governance::GRANT),
        GOVERNANCE_KIND,
        cx,
    )
}

/// The set and rule a grant id assigns, when it places one of the workspace's
/// saved grant sets: `preset:<mint>:<set>:<index>` ([`Preset::assign`]).
#[must_use]
pub fn preset_assigned(id: &GrantId) -> Option<(&str, usize)> {
    let rest = id.as_str().strip_prefix("preset:")?;
    let (_, rest) = rest.split_once(':')?;
    let (set, index) = rest.rsplit_once(':')?;
    Some((set, index.parse().ok()?))
}

#[must_use]
pub fn governance_action(workspace: &str, action: &str) -> TreePath {
    workspace_resource(workspace).action(action)
}

/// Every governance action of `workspace`: `workspace:<id>/kind:tilo.workspace/action:*`.
/// More specific than the workspace's resource, where the Editor's rule denies
/// governance, so a grant here decides each governance action whatever the
/// grantee's role says about the workspace's resource.
#[must_use]
pub fn governance_actions(workspace: &str) -> TreePath {
    workspace_resource(workspace).any(Level::Action)
}

/// What the ids of the grants that make someone an administrator start
/// with: the writing and the reading of each id share one spelling.
const ADMINISTRATOR_GRANT_PREFIX: &str = "workspace-admin-v1:";
const ADMINISTRATOR_MODERATION_GRANT_PREFIX: &str = "workspace-admin-moderation-v1:";

/// The id of the grant that makes `person` an administrator of a workspace.
#[must_use]
pub fn administrator_grant_id(person: &str) -> GrantId {
    GrantId(format!("{ADMINISTRATOR_GRANT_PREFIX}{person}"))
}

/// The grant that makes `person` an administrator of `workspace`, given by its
/// owner `granted_by`: every governance action allowed, on
/// [`governance_actions`].
///
/// An administrator stays a member with a role, an Editor as the workspace's
/// governance writes them, for what they do with the workspace's content.
/// Administering it, they are the owner's equal in all but the owner's place:
/// they hand out every role a workspace hands out, and a membership action
/// reaches every member who is not an administrator; other administrators
/// are the owner's to unmake or remove
/// ([`crate::Refusal::Administrators`]). A grant they give never exceeds
/// what they hold ([`crate::Refusal::AboveActorGrant`]). A ban or a live
/// restriction on them stops their governance with the rest of their
/// changes ([`crate::WorkspacePolicy::check_action`]).
///
/// Workspaces written before this grant took [`governance_actions`] held it on
/// [`workspace_resource`], where the Editor's own Deny at the same node
/// outranked it; [`is_legacy_administrator_grant`] finds those and
/// [`current_administrator_grant`] reads them as this grant.
#[must_use]
pub fn administrator_grant(workspace: &str, person: &str, granted_by: Grantee) -> Grant {
    Grant {
        id: administrator_grant_id(person),
        grantee: Grantee::person(person.to_owned()),
        node: governance_actions(workspace),
        kinds: KindSet::UNDOABLE.union(KindSet::OUTSIDE),
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// Whether `grant` is an administrator's grant of `workspace` in the shape
/// workspaces held before [`administrator_grant`]: the owner's lasting Allow on
/// the workspace's resource, where the Editor's own Deny at the same node
/// outranked it. Anything else under the id (a Deny, an expiring grant) is not
/// one, so reading it as [`administrator_grant`] never widens it.
#[must_use]
pub fn is_legacy_administrator_grant(workspace: &str, grant: &Grant) -> bool {
    grant
        .grantee
        .person_id()
        .is_some_and(|person| grant.id == administrator_grant_id(person))
        && grant.node == workspace_resource(workspace)
        && grant.answer == Answer::Allow
        && grant.lifetime == Lifetime::UntilRevoked
}

/// `grant` as the workspace's policy holds it: an administrator's grant of the
/// shape workspaces held before [`administrator_grant`] becomes that grant,
/// keeping its id and giver, so whom it makes an administrator is one on every
/// device that reads the change ([`is_legacy_administrator_grant`]). Every
/// other grant is itself.
#[must_use]
pub fn current_administrator_grant(workspace: &str, grant: Grant) -> Grant {
    let person = grant.grantee.person_id().map(str::to_owned);
    match person {
        Some(person) if is_legacy_administrator_grant(workspace, &grant) => {
            administrator_grant(workspace, &person, grant.granted_by)
        }
        _ => grant,
    }
}

/// The id of the grant that lets an administrator moderate `person`'s workspace.
#[must_use]
pub fn administrator_moderation_grant_id(person: &str) -> GrantId {
    GrantId(format!("{ADMINISTRATOR_MODERATION_GRANT_PREFIX}{person}"))
}

/// The grant that lets `person`, an administrator of `workspace`, moderate it:
/// every moderation action allowed, as a Moderator may, given beside
/// [`administrator_grant`] by its giver. It sits one level below
/// [`moderation`], where an Editor's own role denies, so it decides every
/// moderation action whatever that role says.
#[must_use]
pub fn administrator_moderation_grant(workspace: &str, person: &str, granted_by: Grantee) -> Grant {
    Grant {
        id: administrator_moderation_grant_id(person),
        grantee: Grantee::person(person.to_owned()),
        node: moderation(workspace).any(Level::Action),
        kinds: KindSet::UNDOABLE.union(KindSet::OUTSIDE),
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// Whose administrator grant `id` names, when it is one
/// ([`administrator_grant_id`]); the moderation grant beside it is not.
#[must_use]
pub fn administrator_grant_person(id: &GrantId) -> Option<&str> {
    id.as_str().strip_prefix(ADMINISTRATOR_GRANT_PREFIX)
}

/// Whether `id` is one of the two grants that make someone an administrator
/// ([`administrator_grant`] and [`administrator_moderation_grant`]), and whose:
/// placing either is making an administrator, taking either back unmaking one.
#[must_use]
pub fn administrator_named(id: &GrantId) -> Option<&str> {
    let id = id.as_str();
    id.strip_prefix(ADMINISTRATOR_GRANT_PREFIX)
        .or_else(|| id.strip_prefix(ADMINISTRATOR_MODERATION_GRANT_PREFIX))
}

/// The node of making and unmaking a workspace's administrators. It is not
/// one of the actions a member runs on its own ([`governance::ALL`]): it is
/// what deciding [`crate::WorkspacePolicy::may_make_administrators`] asks.
/// The owner holds it, and every administrator holds it through their grant
/// on [`governance_actions`].
#[must_use]
pub fn administrators_node(workspace: &str) -> TreePath {
    governance_action(workspace, "administer")
}

/// Where comments live in a workspace, at any depth.
#[must_use]
pub fn comments(workspace: &str) -> TreePath {
    TreePath::workspace(workspace)
        .rest()
        .push(Level::Field, COMMENTS_FIELD)
}

/// Where the workspace's discussion lives: the comments [`DISCUSSION_APP`] keeps.
#[must_use]
pub fn discussion(workspace: &str) -> TreePath {
    TreePath::workspace(workspace).app(DISCUSSION_APP)
}

/// Where reactions live in a workspace, at any depth.
#[must_use]
pub fn reactions(workspace: &str) -> TreePath {
    TreePath::workspace(workspace)
        .rest()
        .push(Level::Field, REACTIONS_FIELD)
}

/// Where moderation lives in a workspace, at any depth.
#[must_use]
pub fn moderation(workspace: &str) -> TreePath {
    TreePath::workspace(workspace)
        .rest()
        .push(Level::Field, MODERATION_FIELD)
}

/// What one who cannot read `workspace`'s grants (a page) asks the workspace to learn
/// its person's role, in order: may they write anywhere in it, moderate it,
/// and govern who holds which role. [`role_answered`] reads the answers.
#[must_use]
pub fn telling_nodes(workspace: &str) -> [TreePath; 3] {
    [
        TreePath::workspace(workspace),
        moderation(workspace).any(Level::Action),
        governance_action(workspace, governance::SET_ROLE),
    ]
}

/// The role the workspace's answers for [`telling_nodes`] describe. A Commenter
/// writes nowhere they ask, so reads as a Viewer.
#[must_use]
pub fn role_answered([writes, moderates, administers]: [bool; 3]) -> Role {
    if administers {
        Role::Owner
    } else if moderates {
        Role::Moderator
    } else if writes {
        Role::Editor
    } else {
        Role::Viewer
    }
}

/// The records each member keeps their own of, which every member reads and only its person
/// changes, as their kinds' declarations say ([`app_fleet::WorkspaceDocument::each_person`]), and
/// the node of each kind in `workspace`.
fn each_persons(
    workspace: &str,
) -> impl Iterator<Item = (&'static app_fleet::WorkspaceDocument, TreePath)> {
    app_fleet::WORKSPACE_DOCUMENTS
        .iter()
        .filter(|kept| kept.each_person.is_some())
        .map(move |kept| {
            (
                kept,
                TreePath::workspace(workspace).app(kept.app).kind(kept.kind),
            )
        })
}

/// Whether `record` of `app` is one member's own record of a kind each member keeps one of
/// ([`each_persons`]): what that member alone changes, decided at the record rather than its kind.
#[must_use]
pub fn is_persons_own_record(app: &str, record: &str) -> bool {
    app_fleet::person_record(app, record).is_some()
}

/// `person`'s own records in `workspace` ([`each_persons`]).
fn persons_own(workspace: &str, person: &str) -> impl Iterator<Item = TreePath> {
    each_persons(workspace)
        .filter_map(move |(kept, node)| Some(node.resource(kept.record_of(person)?)))
}

/// `node` as a decision reads it: a node in a member's own record ([`each_persons`]) is of its
/// kind, whichever kind, if any, its caller named, so the rules on it decide it wherever it is
/// asked from.
#[must_use]
pub fn decided_node(node: &TreePath) -> std::borrow::Cow<'_, TreePath> {
    use crate::Segment;
    let segments = node.segments();
    let app = segments.iter().find_map(|segment| match segment {
        Segment::Name(Level::App, app) => Some(app.as_str()),
        _ => None,
    });
    let record = segments.iter().find_map(|segment| match segment {
        Segment::Name(Level::Resource, record) => Some(record.as_str()),
        _ => None,
    });
    let (Some(app), Some(record)) = (app, record) else {
        return std::borrow::Cow::Borrowed(node);
    };
    let Some((kept, _)) = app_fleet::person_record(app, record) else {
        return std::borrow::Cow::Borrowed(node);
    };
    let kind = kept.kind;
    if node.id_at(Level::Kind) == Some(kind) {
        return std::borrow::Cow::Borrowed(node);
    }
    let mut decided = TreePath::default();
    for segment in segments {
        match segment {
            Segment::Name(Level::Kind, _) => {}
            Segment::Name(Level::Resource, _) => {
                decided.push_name(Level::Kind, kind);
                decided.push_name(Level::Resource, record);
            }
            Segment::Name(level, id) => decided.push_name(*level, id.clone()),
            Segment::Any(level) => decided = decided.any(*level),
            Segment::Rest => decided = decided.rest(),
        }
    }
    std::borrow::Cow::Owned(decided)
}

/// What `person` may do in `workspace` because it is theirs alone: change their own records
/// ([`each_persons`]), such as their view of its layout. Decided for each of the workspace's
/// people when they act
/// ([`crate::Party::owning_records`]), rather than kept as a grant for each of them, so a policy is
/// the size of its rules whatever its number of people; a ban or restriction, which no grant
/// lifts, stops it too.
#[must_use]
pub fn own_records(workspace: &str, person: &str) -> Vec<(TreePath, KindSet)> {
    let mut own: Vec<_> = persons_own(workspace, person)
        .map(|node| (node, KindSet::UNDOABLE))
        .collect();
    // Every member reads who else is in the workspace, a member given only part of it too.
    own.push((workspace_resource(workspace), KindSet::READ));
    own
}

/// The id of `app`'s long-lived connection in a workspace, the one the system takes turns on and
/// runs the app's program for: what its turn's lease is claimed under, and what a delegation of
/// it names ([`crate::Change::SetDelegation`]).
#[must_use]
pub fn connection_id(app: &str) -> String {
    format!("connection/{app}")
}

/// The id of the grant that lets `app` keep its own records ([`app_records_grant`]).
#[must_use]
pub fn app_records_grant_id(app: &str) -> GrantId {
    GrantId(format!("app-records:{app}"))
}

/// The right an installed `app` has in `workspace`: reading and changing its own records, the
/// resources under its app id, when it acts by itself (a trigger, a migration, its own
/// connection). A workspace's policy carries it for each app the workspace has installed, and
/// for no other, so uninstalling the app takes it away; a member may take it back too, and it
/// stays taken back while they have not given it again. It is given by the member who installed
/// it (`installed_by`) and stands only while that member reaches the app's records themselves
/// ([`Grant::stands_in`]). Anything beyond the app's own records still asks.
#[must_use]
pub fn app_records_grant(workspace: &str, app: &str, installed_by: &str) -> Grant {
    Grant {
        id: app_records_grant_id(app),
        grantee: Grantee::app(app),
        node: TreePath::workspace(workspace).app(app),
        kinds: KindSet::READ_UNDOABLE,
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by: Grantee::person(installed_by.to_owned()),
    }
}

/// Whether `grant` is the one installing its app gave it ([`app_records_grant`]): an app's own
/// records, on its own node.
#[must_use]
pub fn is_app_records_grant(grant: &Grant) -> bool {
    grant.grantee.app_id().is_some_and(|app| {
        grant.id == app_records_grant_id(app)
            && grant.node.id_at(Level::App) == Some(app)
            && grant.node.id_at(Level::Kind).is_none()
    }) || dev_build_consent_key(grant).is_some()
}

/// The id of a person's consent to the development build `app` that the device key `publisher`
/// (hex) signed ([`dev_build_consent_grant`]).
#[must_use]
pub fn dev_build_consent_grant_id(app: &str, publisher: &str) -> GrantId {
    GrantId(format!(
        "app-records:{app}@{}",
        publisher.to_ascii_lowercase()
    ))
}

/// A person's consent to a development build in `workspace`: the build `app` that the device
/// key `publisher` (hex) signed keeps its own records, as an installed app does. Installing a
/// development build gives it nothing, so this consent is its only source of that right. The
/// consent names both the build's id and its key, so it stands only while the workspace runs
/// that exact build: a build of the same id that another key signed gets nothing from it.
/// `person` gives it and signs it, and it stands only while they reach those records themselves
/// ([`Grant::stands_in`]).
#[must_use]
pub fn dev_build_consent_grant(workspace: &str, app: &str, publisher: &str, person: &str) -> Grant {
    Grant {
        id: dev_build_consent_grant_id(app, publisher),
        ..app_records_grant(workspace, app, person)
    }
}

/// The device key (hex) whose development build `grant` is a person's consent to
/// ([`dev_build_consent_grant`]); `None` when `grant` is not a consent.
#[must_use]
pub fn dev_build_consent_key(grant: &Grant) -> Option<&str> {
    let app = grant.grantee.app_id()?;
    let key = grant
        .id
        .0
        .strip_prefix("app-records:")?
        .strip_prefix(app)?
        .strip_prefix('@')?;
    (!key.is_empty()
        && grant.node.id_at(Level::App) == Some(app)
        && grant.node.id_at(Level::Kind).is_none()
        && grant.granted_by.person_id().is_some())
    .then_some(key)
}

/// The app the system's settings sections are kept under: the person's appearance, input,
/// notifications and the rest, which every device of theirs reads.
pub const SYSTEM_SETTINGS: &str = "so.tilo.settings.sections";

/// The id of the grant that lets `app` change the system's settings ([`app_settings_grant`]).
#[must_use]
pub fn app_settings_grant_id(app: &str) -> GrantId {
    GrantId(format!("app-settings:{app}"))
}

/// The right the Settings the system ships has in `workspace` beside its own records: reading and
/// changing the system's settings sections ([`SYSTEM_SETTINGS`]), and nothing else of the
/// workspace. Installing gives it only to a package whose signed manifest asks to change every
/// setting (`settings.system`) and whose publisher the system lists as its own, so no other app
/// holds it. Like [`app_records_grant`], a member who installed it gives it (`installed_by`), it
/// stands only while the app is installed and that member reaches the sections themselves, a
/// member may take it back, and it bounds the app: a person acting through Settings still acts
/// under their own grants, and an agent never under Settings'.
#[must_use]
pub fn app_settings_grant(workspace: &str, app: &str, installed_by: &str) -> Grant {
    Grant {
        id: app_settings_grant_id(app),
        grantee: Grantee::app(app),
        node: TreePath::workspace(workspace).app(SYSTEM_SETTINGS),
        kinds: KindSet::READ_UNDOABLE,
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by: Grantee::person(installed_by.to_owned()),
    }
}

/// Whether `grant` is the one installing the system's Settings gave it ([`app_settings_grant`]):
/// the system's settings sections, on their own node.
#[must_use]
pub fn is_app_settings_grant(grant: &Grant) -> bool {
    grant.grantee.app_id().is_some_and(|app| {
        grant.id == app_settings_grant_id(app)
            && grant.node.id_at(Level::App) == Some(SYSTEM_SETTINGS)
            && grant.node.id_at(Level::Kind).is_none()
    })
}

/// Whether `grant` is one an app holds because it is installed ([`app_records_grant`],
/// [`app_settings_grant`]): it stands only while the workspace runs a version of the app.
#[must_use]
pub fn is_install_grant(grant: &Grant) -> bool {
    is_app_records_grant(grant) || is_app_settings_grant(grant)
}

/// Whether `app` may keep its own records by itself in `policy`'s workspace at `cx`: the decision
/// every admission of a write an app makes alone takes ([`Authority::of_acting`] of the app alone
/// at its own node). An app holds only the grants naming it, so this is the grant installing it
/// gave it ([`app_records_grant`]) while that grant stands.
///
/// A workspace that runs no version of the app, or whose members took that grant back, lets it
/// keep nothing there. Its process then writes nothing there, rather than having every change it
/// makes refused.
#[must_use]
pub fn app_keeps_its_records(policy: &crate::WorkspacePolicy, app: &str, cx: &Context<'_>) -> bool {
    let acting = tilo_member_types::Acting::by_app(app);
    Authority::of_acting(&acting, policy, &[])
        .decide(
            &TreePath::workspace(&policy.workspace).app(app),
            tilo_action_types::ActionKind::Undoable,
            cx,
        )
        .answer
        == Answer::Allow
}

/// The id of the grant that bans `person` from a workspace.
#[must_use]
pub fn block_grant_id(person: &str) -> GrantId {
    GrantId(format!("block:{person}"))
}

/// The grant that keeps `person` out of `workspace`: every kind denied on the
/// whole workspace, given by `granted_by`.
#[must_use]
pub fn block_grant(workspace: &str, person: &str, granted_by: Grantee) -> Grant {
    Grant {
        id: block_grant_id(person),
        grantee: Grantee::person(person.to_owned()),
        node: TreePath::workspace(workspace),
        kinds: KindSet::ALL,
        answer: Answer::Deny,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// The id of the grant that restricts `person` in a workspace.
#[must_use]
pub fn restriction_grant_id(person: &str) -> GrantId {
    GrantId(format!("restrict:{person}"))
}

/// The grant that stops `person` changing anything in `workspace` until
/// `until_ms` (Unix milliseconds, exclusive): undoable changes and outside
/// effects denied on the whole workspace, reading left alone. It lapses by itself,
/// so a temporary restriction needs nobody to come back and lift it.
#[must_use]
pub fn restriction_grant(
    workspace: &str,
    person: &str,
    until_ms: u64,
    granted_by: Grantee,
) -> Grant {
    Grant {
        id: restriction_grant_id(person),
        grantee: Grantee::person(person.to_owned()),
        node: TreePath::workspace(workspace),
        kinds: KindSet::UNDOABLE.union(KindSet::OUTSIDE),
        answer: Answer::Deny,
        lifetime: Lifetime::Until(until_ms),
        granted_by,
    }
}

/// A device's own resource in a workspace: `devices/<device hex>`, the node a grant letting an app
/// drive that device is kept on ([`drive_grant`]).
#[must_use]
pub fn device_resource(device: &[u8; 32]) -> String {
    format!("devices/{}", hex::encode(device))
}

/// The id of the grant letting `app` drive `device`: one per app and device.
#[must_use]
pub fn drive_grant_id(app: &str, device: &[u8; 32]) -> GrantId {
    GrantId(format!("device-drive:{app}:{}", hex::encode(device)))
}

/// The app and device a grant id names, when it names a grant letting an app drive a device
/// ([`drive_grant_id`]): the app's id and the device's key.
#[must_use]
pub fn drive_of(id: &str) -> Option<(&str, [u8; 32])> {
    let rest = id.strip_prefix("device-drive:")?;
    let (app, device) = rest.rsplit_once(':')?;
    let device = <[u8; 32]>::try_from(hex::decode(device).ok()?).ok()?;
    (!app.is_empty()).then_some((app, device))
}

/// The grant letting `app` drive `device` in `workspace`, for `kinds` of action, given by
/// `granted_by`: the person's own calls from another of their devices through the app reach that
/// device's actions as far as these kinds go, and the app's own node besides. It is an ordinary
/// grant on the device's node ([`device_resource`]), listed and taken back as any is.
#[must_use]
pub fn drive_grant(
    workspace: &str,
    app: &str,
    device: &[u8; 32],
    kinds: KindSet,
    granted_by: Grantee,
) -> Grant {
    Grant {
        id: drive_grant_id(app, device),
        grantee: Grantee::app(app),
        node: TreePath::workspace(workspace).resource(device_resource(device)),
        kinds,
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// Whether `grants`, a workspace's, let `app` drive `device` in `workspace` now: a live grant
/// naming the app on the device's node ([`drive_grant`]), of `kind` where a call of that kind is
/// decided, of any kind where only whether the app drives the device at all is.
#[must_use]
pub fn drives(
    grants: &[Grant],
    (workspace, app, device): (&str, &str, &[u8; 32]),
    kind: Option<tilo_action_types::ActionKind>,
    cx: &Context<'_>,
) -> bool {
    reaches_device(
        grants,
        (workspace, &Grantee::app(app.to_owned()), device),
        None,
        kind,
        cx,
    )
}

/// Whether `grants`, a workspace's, let `grantee` reach `device` in `workspace` now: a live grant
/// allowing it on the device's node ([`device_resource`]), of `kind` where a call of that kind is
/// decided, of any kind where only whether it reaches the device at all is, and no live grant
/// denying it there. A device belongs to its person: nobody reaches the services it keeps for
/// them by being on it or by a role in a workspace, only by a grant naming them on that device.
/// With `given_by`, only an allowing grant that person gave counts: the device's own person, so a
/// member never lets their agent onto someone else's device; a denial counts whoever wrote it.
#[must_use]
pub fn reaches_device(
    grants: &[Grant],
    (workspace, grantee, device): (&str, &Grantee, &[u8; 32]),
    given_by: Option<&str>,
    kind: Option<tilo_action_types::ActionKind>,
    cx: &Context<'_>,
) -> bool {
    let node = TreePath::workspace(workspace).resource(device_resource(device));
    let on_the_device = |answer: Answer, by: Option<&str>| {
        grants.iter().any(|grant| {
            // A device let an agent do everything there unasked once; such a grant lets it read.
            let kinds = if answer == Answer::Allow && grant.id.as_str().starts_with(WRITTEN_UNASKED)
            {
                KindSet::READ
            } else {
                grant.kinds
            };
            grant.grantee == *grantee
                && grant.node == node
                && grant.answer == answer
                && by.is_none_or(|by| grant.granted_by.person_id() == Some(by))
                && kind.is_none_or(|kind| kinds.contains(kind))
                && grant.is_live(cx)
        })
    };
    on_the_device(Answer::Allow, given_by) && !on_the_device(Answer::Deny, None)
}

/// Where the grants letting an agent reach a device were kept while a device wrote one letting
/// its person's agent do everything there unasked: each still names the agent, and lets it read.
const WRITTEN_UNASKED: &str = "device-agent:";

/// The id of the grant letting `agent`, acting for `person`, reach `device`: one per agent and
/// device, so the person's answer replaces it rather than adding a second.
#[must_use]
pub fn agent_device_grant_id(agent: &str, person: &str, device: &[u8; 32]) -> GrantId {
    GrantId(format!(
        "agent-device:{}:{}",
        crate::agent_answers::agent_key(agent, person),
        hex::encode(device)
    ))
}

/// The agent, its person and the device a grant id names, when it names a grant letting an
/// agent reach a device ([`agent_device_grant_id`]).
#[must_use]
pub fn agent_device_of(id: &str) -> Option<(&str, &str, [u8; 32])> {
    let rest = id
        .strip_prefix("agent-device:")
        .or_else(|| id.strip_prefix(WRITTEN_UNASKED))?;
    let (agent_key, device) = rest.rsplit_once(':')?;
    let (person, agent) = agent_key.split_once('/')?;
    let device = <[u8; 32]>::try_from(hex::decode(device).ok()?).ok()?;
    (!person.is_empty() && !agent.is_empty()).then_some((agent, person, device))
}

/// The grant giving `agent`, acting for `person`, `answer` on `device` in `workspace`, given by
/// `given_by`: allowed by the device's own person, the device's services (its settings, its
/// session's layout, its terminals) reach the agent as far as that person's own reach there;
/// denied, they never do, and nothing that admits the agent again allows it. An ordinary grant
/// on the device's node ([`device_resource`]), listed in Access and answered there.
#[must_use]
pub fn agent_device_grant(
    workspace: &str,
    (agent, person): (&str, &str),
    device: &[u8; 32],
    answer: Answer,
    given_by: &str,
) -> Grant {
    Grant {
        id: agent_device_grant_id(agent, person, device),
        grantee: Grantee::agent(agent, person),
        node: TreePath::workspace(workspace).resource(device_resource(device)),
        kinds: KindSet::ALL,
        answer,
        lifetime: Lifetime::UntilRevoked,
        granted_by: Grantee::person(given_by.to_owned()),
    }
}

/// The device a grant node names, when it is a device's own resource ([`device_resource`]): the
/// node a drive grant is kept on.
#[must_use]
pub fn driven_device(node: &TreePath) -> Option<[u8; 32]> {
    let resource = node.id_at(Level::Resource)?;
    let key = resource.strip_prefix("devices/")?;
    <[u8; 32]>::try_from(hex::decode(key).ok()?).ok()
}

/// The id of the grant letting `app` reach `node`: one per app and node.
#[must_use]
pub fn app_grant_id(app: &str, node: &TreePath) -> GrantId {
    GrantId(format!("{app}:{node}"))
}

/// The grant letting `app` reach `node` for `kinds` of action, given by `granted_by`: what an app
/// reads or writes of a part of the workspace, listed and taken back as any grant is.
#[must_use]
pub fn app_grant(app: &str, node: TreePath, kinds: KindSet, granted_by: Grantee) -> Grant {
    Grant {
        id: app_grant_id(app, &node),
        grantee: Grantee::app(app),
        node,
        kinds,
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// The change letting `app` reach a part of `workspace`, or taking that back: the drive grant on
/// `device`'s node, or the grant on the part `node` names, exactly one of them. `granted_by` is
/// the person giving it.
///
/// # Errors
/// Neither a device nor a node, or a node of another workspace.
pub fn app_grant_change(
    workspace: &str,
    app: &str,
    device: Option<&[u8; 32]>,
    node: Option<&TreePath>,
    kinds: KindSet,
    allowed: bool,
    granted_by: Grantee,
) -> Result<crate::Change, String> {
    let grant = if let Some(device) = device {
        drive_grant(workspace, app, device, kinds, granted_by)
    } else {
        let node = node.ok_or("an app grant names a `device` or a `node`")?;
        if node.workspace_id() != Some(workspace) {
            return Err("an app grant names a part of this workspace".into());
        }
        match driven_device(node) {
            Some(device) => drive_grant(workspace, app, &device, kinds, granted_by),
            None => app_grant(app, node.clone(), kinds, granted_by),
        }
    };
    Ok(if allowed {
        crate::Change::Grant(grant)
    } else {
        crate::Change::Revoke(grant.id)
    })
}

/// The id of the grant that stops `app` carrying out one of its outside capabilities.
#[must_use]
pub fn outside_capability_grant_id(app: &str, capability: &str) -> GrantId {
    GrantId(format!("outside:{app}:{capability}"))
}

/// The app and capability a grant id names, when it names one of an app's outside
/// capabilities ([`outside_capability_grant_id`]).
#[must_use]
pub fn outside_capability_of(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix("outside:")?;
    let (app, capability) = rest.split_once(':')?;
    (!app.is_empty() && !capability.is_empty()).then_some((app, capability))
}

/// The grant that stops `app` carrying out `capability` in `workspace`, given by `granted_by`: a
/// person turning one outside capability off on the app's page. It is a denial of outside effects
/// on the app's node, as any grant is, and its id names the one capability it stops
/// ([`outside_capability_of`]), so the app's other capabilities still go.
#[must_use]
pub fn outside_capability_denial(
    workspace: &str,
    app: &str,
    capability: &str,
    granted_by: Grantee,
) -> Grant {
    Grant {
        id: outside_capability_grant_id(app, capability),
        grantee: Grantee::app(app),
        node: TreePath::workspace(workspace).app(app),
        kinds: KindSet::OUTSIDE,
        answer: Answer::Deny,
        lifetime: Lifetime::UntilRevoked,
        granted_by,
    }
}

/// Whether `grant` stops `app` carrying out `capability`: a denial of outside effects on the
/// app's node that names no capability ([`restriction_grant`], a whole-app denial), or names this
/// one ([`outside_capability_denial`]).
#[must_use]
pub fn outside_denial_stops(grant: &Grant, app: &str, capability: &str) -> bool {
    grant.grantee == Grantee::app(app)
        && grant.answer == Answer::Deny
        && grant.kinds.contains(tilo_action_types::ActionKind::Outside)
        && outside_capability_of(grant.id.as_str())
            .is_none_or(|(named_app, named)| named_app == app && named == capability)
}

/// The governance a Moderator may exercise: removing, banning and
/// restricting members, which the workspace keeps its owner through, and
/// naming the workspace, which is what people find it by.
pub const MODERATOR_GOVERNANCE: [&str; 6] = [
    governance::REMOVE_MEMBER,
    governance::BAN,
    governance::UNBAN,
    governance::RESTRICT,
    governance::UNRESTRICT,
    governance::RENAME,
];

/// One rule of a preset: a grant without its grantee.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rule {
    pub node: TreePath,
    pub kinds: KindSet,
    pub answer: Answer,
}

impl Rule {
    #[must_use]
    pub const fn new(node: TreePath, kinds: KindSet, answer: Answer) -> Self {
        Self {
            node,
            kinds,
            answer,
        }
    }

    /// `rules` as grants, judged as everyone's ([`Self::bound_grantee`]): what a Shortcut's saved
    /// rules bound its run by, whoever it runs for. They are never a member's own grants.
    #[must_use]
    pub fn bound_grants(rules: &[Self]) -> Vec<Grant> {
        let subject = Self::bound_grantee();
        rules
            .iter()
            .enumerate()
            .map(|(index, rule)| Grant {
                id: GrantId::new(index.to_string()),
                grantee: subject.clone(),
                node: rule.node.clone(),
                kinds: rule.kinds,
                answer: rule.answer,
                lifetime: Lifetime::UntilRevoked,
                granted_by: subject.clone(),
            })
            .collect()
    }

    /// Whom [`Self::bound_grants`] name.
    #[must_use]
    pub fn bound_grantee() -> Grantee {
        Grantee::role(Role::Viewer)
    }

    /// The party [`Self::bound_grants`] are: what a Shortcut's run is decided within
    /// ([`crate::Authority::within_shortcut`]).
    #[must_use]
    pub fn bound_party(grants: &[Grant]) -> crate::Party<'_> {
        crate::Party::new(vec![Self::bound_grantee()], grants)
    }
}

/// A named grant set people pick instead of writing grants one by one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub description: String,
    pub rules: Vec<Rule>,
}

/// A preset that cannot be assigned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetError {
    Unnamed,
    Empty,
    /// A rule names no kind.
    NoKinds(usize),
    /// Two rules on the same node share a kind with different answers.
    Contradicts(usize, usize),
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unnamed => f.write_str("a preset needs a name"),
            Self::Empty => f.write_str("a preset needs at least one rule"),
            Self::NoKinds(index) => write!(f, "rule {index} covers no kind of action"),
            Self::Contradicts(first, second) => {
                write!(
                    f,
                    "rules {first} and {second} give one node different answers"
                )
            }
        }
    }
}

impl std::error::Error for PresetError {}

impl Preset {
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>, rules: Vec<Rule>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            rules,
        }
    }

    pub fn validate(&self) -> Result<(), PresetError> {
        if self.name.trim().is_empty() {
            return Err(PresetError::Unnamed);
        }
        if self.rules.is_empty() {
            return Err(PresetError::Empty);
        }
        for (index, rule) in self.rules.iter().enumerate() {
            if rule.kinds.is_empty() {
                return Err(PresetError::NoKinds(index));
            }
            for (other_index, other) in self.rules.iter().enumerate().skip(index.saturating_add(1))
            {
                let shared = rule.kinds.iter().any(|kind| other.kinds.contains(kind));
                if rule.node == other.node && shared && rule.answer != other.answer {
                    return Err(PresetError::Contradicts(index, other_index));
                }
            }
        }
        Ok(())
    }

    /// The preset's grants for `grantee`. Ids are `<prefix>:<index>`.
    #[must_use]
    pub fn assign(
        &self,
        prefix: &str,
        grantee: &Grantee,
        granted_by: &Grantee,
        lifetime: &Lifetime,
    ) -> Vec<Grant> {
        self.rules
            .iter()
            .enumerate()
            .map(|(index, rule)| Grant {
                id: GrantId(format!("{prefix}:{index}")),
                grantee: grantee.clone(),
                node: rule.node.clone(),
                kinds: rule.kinds,
                answer: rule.answer,
                lifetime: *lifetime,
                granted_by: granted_by.clone(),
            })
            .collect()
    }
}

/// The rules a role carries in `workspace`.
///
/// | Role | Grants on the workspace |
/// |---|---|
/// | Viewer | Read: Allow; asking the workspace to take a record in ([`offering`]): Allow |
/// | Commenter | as Viewer; comments, reactions, the discussion app: Allow (Undoable) |
/// | Editor | Read, Undoable: Allow; Outside: Ask; governance, moderation, people's views of the layout: Deny |
/// | Moderator | as Editor; moderation: Allow; `remove-member`, `ban`, `unban`, `restrict`, `unrestrict`, `rename`: Allow |
/// | Owner | everything: Allow |
#[must_use]
pub fn role_rules(role: Role, workspace: &str) -> Vec<Rule> {
    let mut rules = shown_role_rules(role, workspace);

    if !matches!(role, Role::Owner) {
        rules.extend(
            app_fleet::WORKSPACE_DOCUMENTS
                .iter()
                .filter(|kept| kept.readers == app_fleet::Readers::Owner)
                .map(|kept| {
                    Rule::new(
                        TreePath::workspace(workspace).app(kept.app),
                        KindSet::ALL,
                        Answer::Deny,
                    )
                }),
        );
    }
    rules
}

fn shown_role_rules(role: Role, workspace: &str) -> Vec<Rule> {
    let workspace_node = TreePath::workspace(workspace);
    match role {
        Role::Viewer => {
            let mut rules = vec![Rule::new(workspace_node, KindSet::READ, Answer::Allow)];
            rules.extend(asking(workspace));
            rules
        }
        Role::Commenter => {
            let mut rules = vec![
                Rule::new(workspace_node, KindSet::READ, Answer::Allow),
                Rule::new(comments(workspace), KindSet::UNDOABLE, Answer::Allow),
                Rule::new(reactions(workspace), KindSet::UNDOABLE, Answer::Allow),
                Rule::new(discussion(workspace), KindSet::UNDOABLE, Answer::Allow),
            ];
            rules.extend(asking(workspace));
            rules
        }
        Role::Editor => editor_rules(workspace, Answer::Deny),
        Role::Moderator => {
            let mut rules = editor_rules(workspace, Answer::Allow);
            rules.extend(MODERATOR_GOVERNANCE.into_iter().map(|action| {
                Rule::new(
                    governance_action(workspace, action),
                    KindSet::UNDOABLE.union(KindSet::OUTSIDE),
                    Answer::Allow,
                )
            }));
            rules
        }
        Role::Owner => vec![Rule::new(workspace_node, KindSet::ALL, Answer::Allow)],
    }
}

/// The rules that let a member who may not write the workspace offer it a record
/// ([`offering`]), and leave the answer to whoever may ([`answering_offers`]).
fn asking(workspace: &str) -> [Rule; 2] {
    [
        Rule::new(offering(workspace), KindSet::UNDOABLE, Answer::Allow),
        Rule::new(answering_offers(workspace), KindSet::UNDOABLE, Answer::Deny),
    ]
}

fn editor_rules(workspace: &str, moderation_answer: Answer) -> Vec<Rule> {
    let workspace_node = TreePath::workspace(workspace);
    let mut rules = vec![
        Rule::new(
            workspace_node.clone(),
            KindSet::READ_UNDOABLE,
            Answer::Allow,
        ),
        Rule::new(workspace_node, KindSet::OUTSIDE, Answer::Ask),
        Rule::new(
            workspace_resource(workspace),
            KindSet::UNDOABLE.union(KindSet::OUTSIDE),
            Answer::Deny,
        ),
        Rule::new(
            moderation(workspace),
            KindSet::UNDOABLE.union(KindSet::OUTSIDE),
            moderation_answer,
        ),
    ];
    rules.extend(
        each_persons(workspace).map(|(_, node)| Rule::new(node, KindSet::UNDOABLE, Answer::Deny)),
    );
    rules
}

#[must_use]
pub fn role_preset(role: Role, workspace: &str) -> Preset {
    let description = match role {
        Role::Viewer => "Can read everything in the workspace.",
        Role::Commenter => "Can read everything and comment.",
        Role::Editor => {
            "Can read and make undoable changes, except the workspace's own settings; outside effects ask first."
        }
        Role::Moderator => {
            "Can do what an Editor can, moderate other people's content, and remove, ban or restrict members."
        }
        Role::Owner => "Can do everything, including the workspace's members and settings.",
    };
    Preset::new(role.name(), description, role_rules(role, workspace))
}

/// Every role's grants for a new workspace, given by its owner. Ids are
/// `role:<role>:<index>`.
#[must_use]
pub fn workspace_role_grants(workspace: &str, granted_by: &Grantee) -> Vec<Grant> {
    Role::ALL
        .into_iter()
        .flat_map(|role| {
            role_preset(role, workspace).assign(
                &role_grant_prefix(role),
                &Grantee::role(role),
                granted_by,
                &Lifetime::UntilRevoked,
            )
        })
        .collect()
}

/// Whether each of the role `wanted`'s grants gives no more than the role
/// `held` holds on its node ([`crate::WorkspacePolicy::check_within`]). A
/// role's grants are the same in every workspace, so each pair is decided
/// once, in a workspace of no one's.
pub(crate) fn role_within(wanted: Role, held: Role) -> bool {
    static WITHIN: std::sync::OnceLock<Vec<(Role, Role)>> = std::sync::OnceLock::new();
    let grants = |role: Role| {
        let grantee = Grantee::role(role);
        role_preset(role, "roles").assign(
            &role_grant_prefix(role),
            &grantee,
            &grantee,
            &Lifetime::UntilRevoked,
        )
    };
    WITHIN
        .get_or_init(|| {
            let pairs = Role::ALL
                .into_iter()
                .flat_map(|held| Role::ALL.map(|wanted| (wanted, held)));
            pairs
                .filter(|&(wanted, held)| {
                    let holding = grants(held);
                    let holder =
                        Authority::person(crate::Party::new(vec![Grantee::role(held)], &holding));
                    grants(wanted).iter().all(|grant| {
                        crate::WorkspacePolicy::check_within(&holder, grant, &Context::at(0))
                            .is_ok()
                    })
                })
                .collect()
        })
        .contains(&(wanted, held))
}

/// The id prefix of `role`'s built-in grants: `role:<role>`.
fn role_grant_prefix(role: Role) -> String {
    format!("role:{}", role.key())
}

/// Whether `grant` is one of a built-in role's grants: given to the role
/// itself under a `role:<role>:<index>` id. Those are the code's, from
/// [`role_rules`]; a workspace's own adjustments to a role are grants under other
/// ids and custom presets assign `preset:` ids, so neither is one.
#[must_use]
pub fn is_role_grant(grant: &Grant) -> bool {
    let Grantee::Role(role) = grant.grantee else {
        return false;
    };
    grant
        .id
        .as_str()
        .strip_prefix(role_grant_prefix(role).as_str())
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
}

/// `grants` with each built-in role's grants as [`role_rules`] defines them
/// now, so a role's rules have one definition and reach workspaces written before
/// they changed.
///
/// A role the workspace holds any built-in grant of gets exactly the role's
/// current grants, on the workspace that grant names: a stored one the role still
/// has is replaced by the current one in its place, keeping who gave it; one
/// the role no longer has is dropped; one the role gained follows the role's
/// last stored grant, given by whoever gave its first. A role the workspace holds
/// none of stays absent. Every other grant stays as it is, in order. A workspace
/// already current comes back unchanged.
#[must_use]
pub fn current_role_grants(grants: Vec<Grant>) -> Vec<Grant> {
    struct Held {
        role: Role,
        current: Vec<Grant>,
        placed: Vec<bool>,
        last: usize,
    }
    let mut held: Vec<Held> = Vec::new();
    let mut out: Vec<Option<Grant>> = Vec::with_capacity(grants.len());
    for grant in grants {
        if !is_role_grant(&grant) {
            out.push(Some(grant));
            continue;
        }
        let Grantee::Role(role) = grant.grantee else {
            continue;
        };
        if !held.iter().any(|entry| entry.role == role) {
            let Some(workspace) = grant.node.workspace_id() else {
                out.push(Some(grant));
                continue;
            };
            let current = role_preset(role, workspace).assign(
                &role_grant_prefix(role),
                &grant.grantee,
                &grant.granted_by,
                &Lifetime::UntilRevoked,
            );
            held.push(Held {
                role,
                placed: vec![false; current.len()],
                current,
                last: 0,
            });
        }
        let Some(entry) = held.iter_mut().find(|entry| entry.role == role) else {
            continue;
        };
        entry.last = out.len();
        let slot = entry
            .current
            .iter()
            .zip(entry.placed.iter_mut())
            .find(|(current, placed)| current.id == grant.id && !**placed);
        match slot {
            Some((current, placed)) => {
                *placed = true;
                out.push(Some(Grant {
                    granted_by: grant.granted_by,
                    ..current.clone()
                }));
            }
            None => out.push(None),
        }
    }
    let mut gained: Vec<(usize, Vec<Grant>)> = held
        .into_iter()
        .map(|entry| {
            let missing = entry
                .current
                .into_iter()
                .zip(entry.placed)
                .filter(|(_, placed)| !placed)
                .map(|(grant, _)| grant)
                .collect();
            (entry.last, missing)
        })
        .collect();
    gained.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
    for (last, missing) in gained {
        let at = last.saturating_add(1).min(out.len());
        out.splice(at..at, missing.into_iter().map(Some));
    }
    out.into_iter().flatten().collect()
}

/// What an agent is in a workspace, decided in one place.
///
/// An agent acts inside a turn ([`crate::turn::Turn`]), for the person whose
/// message caused it, bounded by its own person: it never holds more than their role,
/// and never more than [`ROLE_CAP`](agent_policy::ROLE_CAP). Every host — the
/// server hosting a workspace, every member admitting its ops, the desktop
/// broker hosting a workspace itself — asks [`role`](agent_policy::role) rather
/// than deciding on its own. A host admits only its own
/// person's agents.
///
/// Two questions about agents are still open. Until they are decided each
/// keeps the answer it was first given, and each is changed here:
///
/// 1. Is an agent's role capped at Editor? [`ROLE_CAP`](agent_policy::ROLE_CAP): yes.
/// 2. What does withdrawing an agent mean? [`WITHDRAWAL_IS_FINAL`](agent_policy::WITHDRAWAL_IS_FINAL): a
///    withdrawn agent device is never admitted again; granting it anew
///    needs a new agent key.
///
/// A member still admits an agent's ops by its delegation's workspaces and
/// expiry only: the app scope of its resource is enforced by the turn's action API.
pub mod agent_policy {
    use crate::Role;

    /// The most an agent ever acts as, whoever it acts for. An agent never
    /// acts as a workspace's owner.
    pub const ROLE_CAP: Role = Role::Editor;

    /// Whether withdrawing an agent from a workspace is final for its device
    /// (open question 2; see the module documentation).
    pub const WITHDRAWAL_IS_FINAL: bool = true;

    /// The role an agent acts with when its person holds `person`: theirs
    /// when [`ROLE_CAP`] holds all of its grants ([`Role::includes`]), and the
    /// cap otherwise.
    #[must_use]
    pub fn role(person: Role) -> Role {
        if ROLE_CAP.includes(person) {
            person
        } else {
            ROLE_CAP
        }
    }
}

/// The preset of [`agent_policy::ROLE_CAP`] the agent `agent` (its id and
/// its own person) acting for `person` in `workspace` carries, before any
/// bound: the delegation a person hands their agent
/// ([`tilo_member_types::Acting::handed`]). Never more than the cap, never more than the
/// person may change, and never the workspace's governance. Only
/// [`tilo_member_types::Acting::handed_preset`] makes it, so every API and every receiver
/// gives an agent the same.
#[must_use]
#[track_caller]
pub(crate) fn agent_preset(workspace: &str, agent: (&str, &str), person: &str) -> Vec<Grant> {
    let grantee = Grantee::agent(agent.0, agent.1);
    let agent = agent.0;
    let granted_by = Grantee::person(person.to_owned());
    let prefix = format!("turn:agent:{agent}");
    let mut grants = role_preset(agent_policy::ROLE_CAP, workspace).assign(
        &prefix,
        &grantee,
        &granted_by,
        &Lifetime::UntilRevoked,
    );
    // It changes its person's own records (their view of the layout) as they do, and no one
    // else's.
    grants.extend(persons_own(workspace, person).map(|node| Grant {
        id: GrantId(format!("{prefix}:view")),
        grantee: grantee.clone(),
        node,
        kinds: KindSet::UNDOABLE,
        answer: Answer::Allow,
        lifetime: Lifetime::UntilRevoked,
        granted_by: granted_by.clone(),
    }));
    grants
}

/// The grants an agent's certificate gives it in `workspace`, `agent` its id and
/// its own person and `person` whom it acts for: the delegation
/// preset its person's certificate names for it ([`agent_preset`]), the one
/// place a certificate's rights become grants, so every host and every receiver
/// decides an agent alike. The workspace's own grants naming the agent narrow it
/// further.
#[must_use]
#[track_caller]
pub fn certified_agent(workspace: &str, agent: (&str, &str), person: &str) -> Vec<Grant> {
    agent_preset(workspace, agent, person)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writing a governance grant's id and reading it back name the same
    /// person: the reading follows the writing.
    #[test]
    fn the_governance_grant_ids_name_their_person() {
        for id in [
            administrator_grant_id("a person"),
            administrator_moderation_grant_id("a person"),
        ] {
            assert_eq!(administrator_named(&id), Some("a person"), "{id}");
        }
    }

    /// A capability's denial stops that capability alone, while a denial naming no capability
    /// stops the app's whole outside reach.
    #[test]
    fn an_outside_capabilitys_denial_names_the_one_it_stops() {
        let denial =
            outside_capability_denial("w", "so.tilo.mail", "smtp.send", Grantee::person("ada"));
        assert_eq!(
            outside_capability_of(denial.id.as_str()),
            Some(("so.tilo.mail", "smtp.send"))
        );
        assert!(outside_denial_stops(&denial, "so.tilo.mail", "smtp.send"));
        assert!(
            !outside_denial_stops(&denial, "so.tilo.mail", "imap.search"),
            "the app's other capabilities still go"
        );
        assert!(!outside_denial_stops(&denial, "so.tilo.tube", "smtp.send"));

        let whole = Grant::new(
            "no-outside",
            Grantee::app("so.tilo.mail"),
            TreePath::workspace("w").app("so.tilo.mail"),
            KindSet::OUTSIDE,
            Answer::Deny,
            Grantee::person("ada"),
        );
        for capability in ["smtp.send", "imap.search"] {
            assert!(
                outside_denial_stops(&whole, "so.tilo.mail", capability),
                "a denial naming no capability stops them all"
            );
        }
        let allow = Grant::new(
            "mail-may",
            Grantee::app("so.tilo.mail"),
            TreePath::workspace("w").app("so.tilo.mail"),
            KindSet::OUTSIDE,
            Answer::Allow,
            Grantee::person("ada"),
        );
        assert!(!outside_denial_stops(&allow, "so.tilo.mail", "smtp.send"));
        assert_eq!(outside_capability_of("no-outside"), None);
    }

    /// An app keeps its own records by itself only where instalment gave it the grant for them:
    /// a workspace that runs no version of it lets it keep nothing, and taking the grant back
    /// stops it again. Another app's records are never its own.
    #[test]
    fn an_app_keeps_its_own_records_only_while_the_grant_installing_it_stands() {
        let mut policy = crate::WorkspacePolicy::new("w", "ada");
        let cx = Context::at_secs(1);
        assert!(
            !app_keeps_its_records(&policy, "so.tilo.mail", &cx),
            "an app nobody installed in the workspace keeps nothing there"
        );

        policy
            .grants
            .push(app_records_grant("w", "so.tilo.mail", "ada"));
        assert!(
            app_keeps_its_records(&policy, "so.tilo.mail", &cx),
            "installing the app gives it its own records"
        );
        assert!(
            !app_keeps_its_records(&policy, "so.tilo.notes", &cx),
            "another app's records are no part of what installing it gave"
        );

        policy.grants.retain(|grant| {
            !is_app_records_grant(grant) || grant.grantee.app_id() != Some("so.tilo.mail")
        });
        assert!(
            !app_keeps_its_records(&policy, "so.tilo.mail", &cx),
            "a grant a member took back stops the app keeping what it kept"
        );
    }
}
