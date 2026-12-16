//! Who may read and write a workspace's files: the one place the workspace's people and grants
//! are asked about them. The mount enforces what this decides for every member, and a member's
//! device is handed the files' bytes only when this lets its person read them.
//!
//! A file change is decided at the node a receiver of the change decides it at
//! ([`fs_protocol::file_action::verb_node`]), and reading at the tree's own records' node, so
//! the mount, the service and every receiver answer the same question.

use std::collections::BTreeMap;

use tilo_action_policy::{Answer, Context, Grantee, Party, TreePath, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_capabilities::Access;
use tilo_member_types::Acting;

/// The nodes a member's access to `workspace`'s files is decided at: the tree's records, listing
/// them and writing a file.
#[must_use]
pub fn nodes(workspace: &str) -> [TreePath; 3] {
    let file_action = |verb| {
        TreePath::workspace(workspace).joined(&fs_protocol::file_action::verb_node(None, verb))
    };
    [
        collab_types::document_node(
            workspace,
            fs_protocol::tree::FILES_APP,
            &fs_protocol::tree::document_id(),
        ),
        file_action(fs_protocol::tree::LIST),
        file_action(fs_protocol::file_action::verbs::WRITE),
    ]
}

/// What `member` may do to `workspace`'s files under `policy` at `context`'s time: write them,
/// only read them, or nothing.
#[must_use]
pub fn decide(
    policy: &WorkspacePolicy,
    workspace: &str,
    member: &str,
    context: &Context<'_>,
) -> Option<Access> {
    decide_party(&policy.party(member), workspace, context)
}

/// [`decide`] for `party`, whoever it decides for: a person, or an agent bounded by its person.
#[must_use]
pub fn decide_party(party: &Party<'_>, workspace: &str, context: &Context<'_>) -> Option<Access> {
    let [records, listing, writing] = nodes(workspace);
    let allows = |node: &TreePath, kind| party.decide(node, kind, context).answer == Answer::Allow;
    if !allows(&records, ActionKind::Read) || !allows(&listing, ActionKind::Read) {
        return None;
    }
    Some(
        if allows(&records, ActionKind::Undoable) && allows(&writing, ActionKind::Undoable) {
            Access::Write
        } else {
            Access::Read
        },
    )
}

/// Where a workspace's files appear in the mount: the path a role's access ranges over.
pub const WORKSPACE_FILES: &str = "/var/workspace";

/// One tree item shared with someone, by the path it stands at now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeShare {
    pub grantee: Grantee,
    pub path: String,
    pub folder: bool,
    pub access: Access,
}

/// The tree items `policy` shares, each by the path its node stands at in `tree`: `(node id,
/// path, folder)` per entry, as the workspace's tree lists it now. A share is a grant on the
/// tree's own node of one item ([`fs_protocol::file_action::node_scope`]), which the shared
/// folder tree model writes for a person let into one file or folder.
#[must_use]
pub fn tree_shares(policy: &WorkspacePolicy, tree: &[(String, String, bool)]) -> Vec<TreeShare> {
    policy
        .grants
        .iter()
        .filter(|grant| grant.answer == Answer::Allow)
        .filter_map(|grant| {
            let node = fs_protocol::file_action::node_of_scope(&grant.node)?;
            let (path, folder) = tree
                .iter()
                .find(|(id, ..)| id == node)
                .map(|(_, path, folder)| (path.clone(), *folder))?;
            let access = if grant.kinds.contains(ActionKind::Undoable) {
                Access::Write
            } else if grant.kinds.contains(ActionKind::Read) {
                Access::Read
            } else {
                return None;
            };
            Some(TreeShare {
                grantee: grant.grantee.clone(),
                path,
                folder,
                access,
            })
        })
        .collect()
}

/// Whether `member` reads the tree item at `path`: by their role over the whole workspace, by a
/// share of that item, or by a share of a folder above it.
#[must_use]
pub fn reads_path(
    policy: &WorkspacePolicy,
    workspace: &str,
    member: &str,
    path: &str,
    tree: &[(String, String, bool)],
    context: &Context<'_>,
) -> bool {
    let party = policy.party(member);
    reads_path_as((&party, &party), workspace, (path, tree), context)
}

/// [`reads_path`] for `whole`, the party deciding the whole tree, and `items`, the one the shares
/// of items are decided for: each share as a grant, so a Deny beside it and its lifetime hold. An
/// agent's `items` names the agent alone: a share made to its person does not reach it. A Deny
/// either names over the whole tree keeps every item of it from them.
#[must_use]
pub fn reads_path_as(
    (whole, items): (&Party<'_>, &Party<'_>),
    workspace: &str,
    (path, tree): (&str, &[(String, String, bool)]),
    context: &Context<'_>,
) -> bool {
    if decide_party(whole, workspace, context).is_some() {
        return true;
    }
    let [records, listing, _] = nodes(workspace);
    let denied = |party: &Party<'_>, node: &TreePath| {
        let decision = party.decide(node, ActionKind::Read, context);
        decision.answer == Answer::Deny && decision.grant().is_some()
    };
    if [whole, items]
        .into_iter()
        .any(|party| denied(party, &records) || denied(party, &listing))
    {
        return false;
    }
    tree.iter()
        .filter(|(_, at, folder)| {
            at == path
                || (*folder
                    && path
                        .strip_prefix(at.as_str())
                        .is_some_and(|rest| rest.starts_with('/')))
        })
        .any(|(node, ..)| {
            let node = fs_protocol::file_action::node_scope(workspace, node);
            items.decide(&node, ActionKind::Read, context).answer == Answer::Allow
        })
}

/// Whether `grantee` is `acting` or one of the people they act for: the reach a capability has,
/// asked of the grantee alone.
#[must_use]
pub fn grantee_reaches(grantee: &Grantee, acting: &Acting) -> bool {
    tilo_capabilities::CapOverride::new(
        grantee.clone(),
        tilo_capabilities::Scope::FsPath(String::new()),
        tilo_capabilities::Effect::WorkspaceFileAccess,
        Access::Read,
    )
    .reaches(acting)
}

/// The access list the Files mounts enforce, and when it next changes by itself.
pub struct Listed {
    /// Who may read and write which files, in the mounts' terms.
    pub authority: tilo_capabilities::FsAuthority,
    /// The earliest instant (Unix milliseconds) a member's time-limited grant lapses at: the list
    /// is to be made again then.
    pub refresh_at: Option<u64>,
}

/// The file access of `workspaces`, as the Files mounts of this device enforce it: the folders
/// each workspace grants its apps through its own governance, and what each member may do to the
/// workspace's files as its policy decides it ([`decide`]). Role access is scoped to the
/// workspace's own directory within the shared mount.
///
/// A grant to `person` is listed twice: once by the person's key and once by `device`'s, which
/// is the identity the mount itself authenticates as, so translation can never widen a grant and
/// a revoked one takes both away.
#[must_use]
pub fn list<'a>(
    workspaces: impl IntoIterator<Item = &'a tilo_desktop_model::Workspace>,
    person: &str,
    device: Option<[u8; 32]>,
    trees: &BTreeMap<String, Vec<(String, String, bool)>>,
) -> Listed {
    use tilo_action_policy::Grantee;
    use tilo_action_types::Lifetime;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::Effect;
    use tilo_capabilities::Scope;
    use tilo_member_types::Acting;

    let acting = person_key(person).map(|key| Acting::person(hex::encode(key)));
    let mut capabilities = Vec::new();
    let context = Context::at_time(tilo_clock::wall());
    let mut next_refresh: Option<u64> = None;
    for workspace in workspaces {
        for capability in workspace.sandbox.iter().filter(|capability| {
            capability.is_durable()
                && matches!(capability.scope, Scope::FsPath(_))
                && matches!(capability.effect, Effect::Grant | Effect::Restrict)
        }) {
            push_with_device(&mut capabilities, capability, acting.as_ref(), device);
        }
        let id = workspace.id().to_string();
        let Some(path) = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
        else {
            continue;
        };
        let [node, listing, writing] = nodes(&id);
        let refresh_at = workspace
            .policy
            .grants
            .iter()
            .filter_map(|grant| match grant.lifetime {
                Lifetime::Until(at)
                    if at > context.now_unix_ms
                        && [&node, &listing, &writing]
                            .into_iter()
                            .any(|target| context.covers(&grant.node, target)) =>
                {
                    Some(at)
                }
                _ => None,
            })
            .min();
        next_refresh = match (next_refresh, refresh_at) {
            (Some(next), Some(at)) => Some(next.min(at)),
            (next, at) => next.or(at),
        };
        let scope = Scope::FsPath(path.to_string_lossy().into_owned());
        capabilities.push(
            CapOverride::new(
                Grantee::role(tilo_action_policy::Role::Viewer),
                scope.clone(),
                Effect::WorkspaceFileBoundary,
                Access::Read,
            )
            .with_id(format!("workspace-files:{id}"))
            .lasting(Lifetime::UntilRevoked),
        );
        for (member, _) in workspace.policy.people() {
            let Some(access) = decide(&workspace.policy, &id, &member, &context) else {
                continue;
            };
            let capability = CapOverride::new(
                Grantee::person(member.clone()),
                scope.clone(),
                Effect::WorkspaceFileAccess,
                access,
            )
            .with_id(format!("role:{id}:{member}"))
            .lasting(refresh_at.map_or(Lifetime::UntilRevoked, Lifetime::Until));
            push_with_device(&mut capabilities, &capability, acting.as_ref(), device);
        }
        // Each item shared with someone is their own reach into the mount: a file's path, or a
        // folder's whole subtree, so a person let into one item reads only it.
        if let Some(tree) = trees.get(&id) {
            for share in tree_shares(&workspace.policy, tree) {
                let capability = CapOverride::new(
                    share.grantee.clone(),
                    Scope::FsPath(path.join(&share.path).to_string_lossy().into_owned()),
                    Effect::WorkspaceFileAccess,
                    share.access,
                )
                .with_id(format!("file-share:{id}:{}", share.path))
                .lasting(Lifetime::UntilRevoked);
                push_with_device(&mut capabilities, &capability, acting.as_ref(), device);
            }
        }
    }
    Listed {
        authority: tilo_capabilities::FsAuthority { capabilities },
        refresh_at: next_refresh,
    }
}

fn person_key(person: &str) -> Option<[u8; 32]> {
    hex::decode(person).ok()?.try_into().ok()
}

/// List `capability` as it stands, and again bound to this device's key when it reaches the
/// person sitting here: the mount acts as the device, so the person's grants must reach it
/// without widening anything.
fn push_with_device(
    capabilities: &mut Vec<tilo_capabilities::CapOverride>,
    capability: &tilo_capabilities::CapOverride,
    acting: Option<&tilo_member_types::Acting>,
    device: Option<[u8; 32]>,
) {
    capabilities.push(capability.clone());
    let (Some(device), Some(acting)) = (device, acting) else {
        return;
    };
    if !capability.reaches(acting) {
        return;
    }
    let mut bound = capability.clone();
    bound.grantee = tilo_action_policy::Grantee::Member(tilo_member_types::MemberId::person(
        hex::encode(device),
    ));
    capabilities.push(bound);
}

impl crate::workspaces::Workspaces {
    /// [`list`] for the workspaces this service holds: each one's policy and the grants its apps
    /// hold in it, both as the workspace's governance keeps them.
    pub async fn files_access(&self, person: &str, device: Option<[u8; 32]>) -> Listed {
        let mut held = Vec::new();
        let mut trees = BTreeMap::new();
        for id in self.held_workspaces() {
            let Some(parsed) = tilo_desktop_model::WorkspaceId::parse(&id) else {
                continue;
            };
            let Some(policy) = self.policy_of(&id).await else {
                continue;
            };
            let mut workspace = tilo_desktop_model::Workspace::new(parsed, "");
            workspace.policy = policy;
            workspace.sandbox = self.sandbox_of(&id).await;
            held.push(workspace);
            trees.insert(
                id.clone(),
                self.tree_items(parsed).await.unwrap_or_default(),
            );
        }
        list(&held, person, device, &trees)
    }

    /// Every node of `workspace`'s tree as `(id, path, folder)`, the node a share of it is given
    /// at with the path it stands at now, so a grant on the node reaches its place in the mount.
    /// `None` while this device cannot read the tree. Read on the part's runtime, on a thread of
    /// its own: the tree's read waits for the workspace's records, which that runtime serves
    /// meanwhile, and what the read opens ends with the part.
    pub(crate) async fn tree_items(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
    ) -> Option<Vec<(String, String, bool)>> {
        // The part and the wait on its end are taken together, so a read asked as the part stops
        // is not made at all, and one made holds the part while it runs and lets go of the tree
        // when the part stops: a stop never waits on it, and never ends with the tree held.
        let (part, ended) = tilo_rt::part_and_its_end().ok()?;
        let puts = self.puts();
        let read = part.spawn_pinned(move || async move {
            let mut items = Vec::new();
            let mut read_tree = |tree: &mut tilo_fs::namespace::Namespace| {
                for node in tree.live_node_ids() {
                    let Some(entry) = tree.entry_for_node(&node) else {
                        continue;
                    };
                    let Some(path) = tree.path_for_id(&node) else {
                        continue;
                    };
                    items.push((
                        node,
                        path.trim_start_matches('/').to_owned(),
                        entry.kind == tilo_fs::namespace::NodeKind::Dir,
                    ));
                }
                Ok(serde_json::Value::Null)
            };
            let read = tokio::select! {
                read = puts.read(workspace, &mut read_tree) => read.is_ok(),
                () = ended => false,
            };
            read.then_some(items)
        });
        read.await.ok().flatten()
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion"
)]
mod tests {
    use super::*;
    use tilo_action_policy::{Answer, Grantee, Role};
    use tilo_action_types::Lifetime;
    use tilo_capabilities::Access;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::Effect;
    use tilo_capabilities::FsAuthority;
    use tilo_capabilities::Scope;
    use tilo_desktop_model::{Layout, Workspace};
    use tilo_member_types::Acting;

    /// A share of one item is the one item: the mount is told its place alone, and a reading asks
    /// for it and denies what stands beside it.
    #[test]
    fn a_shared_item_is_the_only_one_the_mount_and_a_reading_let_in() {
        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        let id = workspace.id().to_string();
        let tree = vec![
            ("record:trip".to_owned(), "Trip".to_owned(), true),
            ("record:notes".to_owned(), "Trip/notes.md".to_owned(), false),
            ("record:other".to_owned(), "Trip/other.md".to_owned(), false),
        ];
        let mut policy = tilo_action_policy::WorkspacePolicy::new(id.clone(), "owner");
        policy.grants.push(tilo_action_policy::Grant::new(
            "share:notes",
            Grantee::person(PERSON),
            fs_protocol::file_action::node_scope(&id, "record:notes"),
            tilo_action_types::KindSet::READ,
            Answer::Allow,
            Grantee::person("owner"),
        ));
        workspace.policy = policy;

        let shares = tree_shares(&workspace.policy, &tree);
        assert_eq!(shares.len(), 1, "one item is shared: {shares:?}");
        assert_eq!(shares[0].path, "Trip/notes.md");
        assert!(!shares[0].folder);

        let context =
            Context::at_time(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1));
        assert!(reads_path(
            &workspace.policy,
            &id,
            PERSON,
            "Trip/notes.md",
            &tree,
            &context
        ));
        assert!(
            !reads_path(
                &workspace.policy,
                &id,
                PERSON,
                "Trip/other.md",
                &tree,
                &context
            ),
            "a file beside the shared one is not shared"
        );

        let mut trees = BTreeMap::new();
        trees.insert(id.clone(), tree);
        let listed = list(std::slice::from_ref(&workspace), PERSON, None, &trees).authority;
        let root = tilo_paths::workspace_tree(std::path::Path::new(WORKSPACE_FILES), &id)
            .expect("the workspace's place in the mount");
        let notes = root.join("Trip/notes.md").to_string_lossy().into_owned();
        let other = root.join("Trip/other.md").to_string_lossy().into_owned();
        let capability = |path: &str| {
            listed.capabilities.iter().find(|cap| {
                matches!(&cap.scope, Scope::FsPath(at) if at == path)
                    && cap.effect == Effect::WorkspaceFileAccess
            })
        };
        let allowed = capability(&notes).expect("the shared file's place is in the list");
        assert_eq!(allowed.access, Access::Read);
        assert!(
            capability(&other).is_none(),
            "the file beside it is nowhere in the list"
        );
    }

    /// The list the mounts of the device `device` are told for `tree`'s workspaces, as `person`.
    fn listed(tree: &Layout, person: &str, device: Option<[u8; 32]>) -> FsAuthority {
        list(&tree.workspaces, person, device, &BTreeMap::new()).authority
    }

    const PERSON: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const FOLDER: &str = "/var/workspace/brief";

    fn tree_with(grant: CapOverride) -> Layout {
        let mut workspace = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Home");
        workspace.sandbox.push(grant);
        Layout {
            workspaces: vec![workspace],
            ..Layout::default()
        }
    }

    fn app_folder_grant() -> CapOverride {
        CapOverride::grant(
            Grantee::person(PERSON),
            Scope::FsPath(FOLDER.into()),
            Access::Read,
        )
        .through("so.tilo.notes")
    }

    /// Does the list the mounts are told let `acting` read `path` ? This is the decision every
    /// Files open asks ([`tilo_capabilities::decide_capability`]), so an answer here is the daemon's
    /// answer.
    fn may_read(list: &FsAuthority, acting: &Acting, path: &str) -> bool {
        tilo_capabilities::decide_capability(
            acting,
            &tilo_capabilities::ResourceRef::FsPath(path.into()),
            Access::Read,
            &list.capabilities,
            Some(0),
        ) == tilo_capabilities::CapDecision::Allow
    }

    /// [`may_read`] for a write.
    fn may_write(list: &FsAuthority, acting: &Acting, path: &str) -> bool {
        tilo_capabilities::decide_capability(
            acting,
            &tilo_capabilities::ResourceRef::FsPath(path.into()),
            Access::Write,
            &list.capabilities,
            Some(0),
        ) == tilo_capabilities::CapDecision::Allow
    }

    tilo_test_env::scenario! {
        fn the_list_the_mounts_are_told_grants_what_the_workspace_grants_now;

        phase a_members_role_decides_whether_they_write_the_workspace_files;
        {
            const MEMBER: &str = "2222222222222222222222222222222222222222222222222222222222222222";
            let member = Acting::person(MEMBER);
            let mut tree = tree_with(app_folder_grant());
            let note = format!("{WORKSPACE_FILES}/{}/{}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR, tree.workspaces[0].id());
            tree.workspaces[0].policy.add_member(MEMBER, Role::Viewer);
            let other = Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Other");
            let other_note = format!("{WORKSPACE_FILES}/{}/{}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR, other.id());
            tree.workspaces.push(other);
            let read_only = listed(&tree, PERSON, None);
            assert!(
                may_read(&read_only, &member, &note),
                "a member reads the workspace's files"
            );
            assert!(
                !may_write(&read_only, &member, &note),
                "a member with a read-only role cannot write them"
            );

            tree.workspaces[0].policy.add_member(MEMBER, Role::Editor);
            let editing = listed(&tree, PERSON, None);
            assert!(may_write(&editing, &member, &note), "an editor writes them");
            assert_ne!(
                editing.capabilities, read_only.capabilities,
                "a role change is a new list, so the daemon is handed it"
            );

            assert!(!may_read(&editing, &member, &other_note));
            assert!(!may_read(&editing, &member, "/var/workspace/personal.txt"));

            let node = collab_types::document_node(&tree.workspaces[0].id().to_string(), fs_protocol::tree::FILES_APP, &fs_protocol::tree::document_id());
            tree.workspaces[0].policy.grants.push(tilo_action_policy::Grant {
                id: tilo_action_policy::GrantId("files-override".into()),
                grantee: Grantee::person(MEMBER),
                node,
                kinds: tilo_action_types::KindSet::READ,
                answer: Answer::Deny,
                lifetime: Lifetime::UntilRevoked,
                granted_by: Grantee::person(PERSON),
            });
            let explicit_allow = CapOverride::grant(
                Grantee::person(MEMBER),
                Scope::FsPath(WORKSPACE_FILES.into()),
                Access::Write,
            );
            tree.workspaces[0].sandbox.push(explicit_allow);
            let overridden = listed(&tree, PERSON, None);
            assert!(!may_read(&overridden, &member, &note));
            assert!(!may_read(&overridden, &member, &other_note));
            assert!(may_read(&overridden, &member, "/var/workspace/personal.txt"));
            tree.workspaces[0].sandbox.pop();

            tree.workspaces[0].policy.members.remove(MEMBER);
            let removed = listed(&tree, PERSON, None);
            assert!(
                !may_read(&removed, &member, &note),
                "a removed member reads nothing"
            );
            assert!(!may_write(&removed, &member, &note));
        }

        phase a_grant_on_the_files_decides_over_the_role;
        {
            const MEMBER: &str = "3333333333333333333333333333333333333333333333333333333333333333";
            let member = Acting::person(MEMBER);
            let mut tree = tree_with(app_folder_grant());
            tree.workspaces[0].policy.add_member(MEMBER, Role::Editor);
            let workspace = tree.workspaces[0].policy.workspace.clone();
            let note = format!("{WORKSPACE_FILES}/{}/{workspace}/brief/plan.md", tilo_paths::WORKSPACE_TREES_DIR);
            tree.workspaces[0].policy.grants.push(tilo_action_policy::Grant::new(
                "files-read-only",
                Grantee::person(MEMBER),
                tilo_action_policy::TreePath::workspace(workspace)
                    .joined(&fs_protocol::file_action::tree_node()),
                tilo_action_types::KindSet::UNDOABLE,
                Answer::Deny,
                Grantee::person(PERSON),
            ));
            let listed = listed(&tree, PERSON, None);
            assert!(may_read(&listed, &member, &note), "the role still lets them read");
            assert!(
                !may_write(&listed, &member, &note),
                "a Deny on the files' node takes writing away, as every holder decides it"
            );
        }

        phase a_revoked_folder_is_refused_at_the_next_open_and_the_app_keeps_running;
        {
            let device = Some([9u8; 32]);
            let grant = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath(FOLDER.into()),
                Access::Read,
            )
            .with_id("brief");
            let keeps = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath("/var/workspace/notes".into()),
                Access::Read,
            )
            .with_id("notes");
            let mut tree = tree_with(grant);
            tree.workspaces[0].sandbox.push(keeps);
            let actor = Acting::person(PERSON);
            let published = listed(&tree, PERSON, device);
            assert!(may_read(&published, &actor, &format!("{FOLDER}/plan.md")));
            // The device key the mount authenticates as holds the same grant.
            assert!(may_read(
                &published,
                &Acting::person(hex::encode([9u8; 32])),
                &format!("{FOLDER}/plan.md")
            ));

            // The person takes the folder back while an app has it open.
            assert!(tilo_capabilities::sandbox::revoke(&mut tree.workspaces[0].sandbox, "brief"));
            let now = listed(&tree, PERSON, device);
            assert!(
                !may_read(&now, &actor, &format!("{FOLDER}/plan.md")),
                "the next open is refused"
            );
            assert!(
                may_read(&now, &actor, "/var/workspace/notes/today.md"),
                "everything else the app reaches still works: it is not restarted"
            );
        }

        phase only_durable_file_capabilities_are_published;
        {
            let transient = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::FsPath("/var/workspace/scratch".into()),
                Access::Read,
            )
            .through("so.tilo.notes")
            .lasting(tilo_action_types::Lifetime::Session);
            let device_only = CapOverride::grant(
                Grantee::person(PERSON),
                Scope::Device(tilo_capabilities::DeviceCap::Camera),
                Access::Read,
            )
            .through("so.tilo.notes");
            let mut tree = tree_with(app_folder_grant());
            tree.workspaces[0].sandbox.push(transient);
            tree.workspaces[0].sandbox.push(device_only);
            let published = listed(&tree, PERSON, None);
            let ordinary: Vec<_> = published.capabilities.iter()
                .filter(|cap| cap.effect != Effect::WorkspaceFileBoundary)
                .collect();
            assert_eq!(ordinary.len(), 1);
            assert!(matches!(ordinary[0].scope, Scope::FsPath(_)));
            assert_eq!(ordinary[0].effect, Effect::Grant);
            assert_eq!(published.capabilities.len(), 2);
        }
    }
}
