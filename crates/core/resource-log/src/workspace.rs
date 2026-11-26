//! The workspace log: members, their devices, grants and servers, as resources of the
//! workspace's own log, and the decisions every device derives from them.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::action::{Action, ApplyError, Apps, Edit, Tx, Verb, refuse};
use crate::id::{
    DeviceKey, Hash, LogId, MemberId, Position, ResourceId, Signature, Signer, WorkspaceId, verify,
};
use crate::state::{Field, LogState, Resource, ResourceType};
use crate::value::{OrderKey, Value};

pub const APP: &str = "tilo.workspace";
const CERTIFICATE_LABEL: &str = "tilo resource-log device certificate";

pub fn workspace_type() -> ResourceType {
    ResourceType::new(APP, "workspace")
}
pub fn member_type() -> ResourceType {
    ResourceType::new(APP, "member")
}
pub fn device_type() -> ResourceType {
    ResourceType::new(APP, "device")
}
pub fn grant_type() -> ResourceType {
    ResourceType::new(APP, "grant")
}
pub fn server_type() -> ResourceType {
    ResourceType::new(APP, "server")
}

/// A person's identity key certifies one of their devices for a workspace.
pub fn certify(identity: &Signer, workspace: WorkspaceId, device: DeviceKey) -> Signature {
    identity.sign(
        CERTIFICATE_LABEL,
        &postcard::to_allocvec(&(workspace, device)).unwrap_or_default(),
    )
}

pub fn certificate_valid(
    member: MemberId,
    workspace: WorkspaceId,
    device: DeviceKey,
    certificate: &Signature,
) -> bool {
    verify(
        &member.0,
        CERTIFICATE_LABEL,
        &postcard::to_allocvec(&(workspace, device)).unwrap_or_default(),
        certificate,
    )
}

/// What a grant decides.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub enum Effect {
    Allow,
    Ask,
    Deny,
}

impl Effect {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "allow" => Some(Self::Allow),
            "ask" => Some(Self::Ask),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }
}

/// How far below its resource a grant reaches.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub enum Depth {
    /// The resource itself.
    Itself,
    /// Its direct children.
    Children,
    /// It and everything below it.
    Subtree,
}

impl Depth {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "itself" => Some(Self::Itself),
            "children" => Some(Self::Children),
            "subtree" => Some(Self::Subtree),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Itself => "itself",
            Self::Children => "children",
            Self::Subtree => "subtree",
        }
    }
}

/// Who a grant is for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Debug)]
pub enum Grantee {
    Member(MemberId),
    Role(String),
}

/// A grant.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Grant {
    pub who: Grantee,
    pub scope: ResourceId,
    pub depth: Depth,
    pub resource_type: Option<ResourceType>,
    pub action: Option<String>,
    pub effect: Effect,
}

impl Grant {
    /// The fields of a grant resource.
    pub fn fields(&self) -> Vec<(String, Field)> {
        let mut out = vec![
            (
                "who".to_owned(),
                Field::Value(match &self.who {
                    Grantee::Member(m) => Value::Member(*m),
                    Grantee::Role(r) => Value::Text(r.clone()),
                }),
            ),
            ("scope".to_owned(), Field::Value(Value::Id(self.scope))),
            (
                "depth".to_owned(),
                Field::Value(Value::Text(self.depth.as_str().to_owned())),
            ),
            (
                "effect".to_owned(),
                Field::Value(Value::Text(self.effect.as_str().to_owned())),
            ),
        ];
        if let Some(t) = &self.resource_type {
            out.push((
                "resource_type".to_owned(),
                Field::Value(Value::Text(format!("{}/{}", t.app, t.name))),
            ));
        }
        if let Some(a) = &self.action {
            out.push(("action".to_owned(), Field::Value(Value::Text(a.clone()))));
        }
        out
    }

    fn from_resource(r: &Resource) -> Option<Self> {
        let who = match r.value("who")? {
            Value::Member(m) => Grantee::Member(*m),
            Value::Text(role) => Grantee::Role(role.clone()),
            _ => return None,
        };
        let resource_type = match r.value("resource_type") {
            Some(Value::Text(t)) => {
                let (app, name) = t.split_once('/')?;
                Some(ResourceType::new(app, name))
            }
            _ => None,
        };
        Some(Self {
            who,
            scope: r.value("scope")?.as_id()?,
            depth: Depth::parse(r.value("depth")?.as_text()?)?,
            resource_type,
            action: r
                .value("action")
                .and_then(Value::as_text)
                .map(str::to_owned),
            effect: Effect::parse(r.value("effect")?.as_text()?)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MemberInfo {
    roles: BTreeSet<String>,
    acts_for: Option<MemberId>,
}

/// One key's values over the workspace log's positions, oldest first: each with the
/// position it took effect at, `None` while the key is gone.
#[derive(Clone, Debug)]
struct Versions<T>(Vec<(Position, Option<T>)>);

impl<T> Default for Versions<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: PartialEq> Versions<T> {
    fn at(&self, position: Position) -> Option<&T> {
        let i = self.0.partition_point(|(p, _)| *p <= position);
        i.checked_sub(1)
            .and_then(|i| self.0.get(i))
            .and_then(|(_, v)| v.as_ref())
    }

    fn set(&mut self, position: Position, value: Option<T>) {
        if self.0.last().map(|(_, v)| v) == Some(&value) || (self.0.is_empty() && value.is_none()) {
            return;
        }
        match self.0.last_mut() {
            Some((p, v)) if *p == position => *v = value,
            _ => self.0.push((position, value)),
        }
    }

    fn truncate_after(&mut self, position: Position) {
        let keep = self.0.partition_point(|(p, _)| *p <= position);
        self.0.truncate(keep);
    }
}

/// The workspace's members, devices, grants and servers over every position, appended
/// to as the workspace log moves. A reading at a position ignores what came later, so
/// readers at older positions stay right while it grows, and its size is the number of
/// changes, not positions times members.
#[derive(Debug, Default)]
struct Tables {
    members: HashMap<MemberId, Versions<MemberInfo>>,
    devices: HashMap<DeviceKey, Versions<MemberId>>,
    grants: HashMap<ResourceId, Versions<Grant>>,
    /// The grant resources that were ever at a scope.
    by_scope: HashMap<ResourceId, BTreeSet<ResourceId>>,
    /// What a member or device resource stands for, to follow its removal.
    member_of: HashMap<ResourceId, MemberId>,
    device_of: HashMap<ResourceId, DeviceKey>,
    servers: Versions<Vec<DeviceKey>>,
    replication: Versions<usize>,
    /// The position the tables are complete up to.
    head: Position,
}

impl Tables {
    /// Takes in the resources `ids` of the workspace log as they are in `state`, at
    /// `position`.
    fn apply(
        &mut self,
        state: &LogState,
        ids: impl IntoIterator<Item = ResourceId>,
        position: Position,
    ) {
        let mut servers_changed = false;
        for id in ids {
            let resource = state.get(id).filter(|r| r.resource_type.app == APP);
            let live = resource.filter(|_| !state.is_removed(id));
            if id == state.log {
                servers_changed = true;
                let replication = live
                    .and_then(|r| r.value("replication"))
                    .and_then(|v| {
                        if let Value::Int(n) = v {
                            usize::try_from(*n).ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(2)
                    .max(1);
                self.replication.set(position, Some(replication));
                continue;
            }
            let Some(r) = resource else { continue };
            match r.resource_type.name.as_str() {
                "member" => {
                    let Some(identity) = r
                        .value("identity")
                        .and_then(Value::as_member)
                        .or_else(|| self.member_of.get(&id).copied())
                    else {
                        continue;
                    };
                    self.member_of.insert(id, identity);
                    let info = live.map(|r| MemberInfo {
                        roles: r
                            .field("roles")
                            .and_then(Field::set)
                            .map(|s| {
                                s.iter()
                                    .filter_map(Value::as_text)
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default(),
                        acts_for: r.value("acts_for").and_then(Value::as_member),
                    });
                    self.members
                        .entry(identity)
                        .or_default()
                        .set(position, info);
                }
                "device" => {
                    let Some(key) = r
                        .value("key")
                        .and_then(device_key)
                        .or_else(|| self.device_of.get(&id).copied())
                    else {
                        continue;
                    };
                    self.device_of.insert(id, key);
                    let member = live.and_then(|r| r.value("member").and_then(Value::as_member));
                    self.devices.entry(key).or_default().set(position, member);
                }
                "grant" => {
                    let grant = live.and_then(Grant::from_resource);
                    if let Some(g) = &grant {
                        self.by_scope.entry(g.scope).or_default().insert(id);
                    }
                    self.grants.entry(id).or_default().set(position, grant);
                }
                "server" => servers_changed = true,
                _ => {}
            }
        }
        if servers_changed {
            let list = state
                .children(state.log, "servers", 0, usize::MAX)
                .into_iter()
                .filter(|id| !state.is_removed(*id))
                .filter_map(|id| state.get(id)?.value("device").and_then(device_key))
                .collect();
            self.servers.set(position, Some(list));
        }
        self.head = self.head.max(position);
    }

    /// Forgets what was taken in after `position`: entries taken back.
    fn truncate_after(&mut self, position: Position) {
        if self.head <= position {
            return;
        }
        self.members
            .values_mut()
            .for_each(|v| v.truncate_after(position));
        self.devices
            .values_mut()
            .for_each(|v| v.truncate_after(position));
        self.grants
            .values_mut()
            .for_each(|v| v.truncate_after(position));
        self.servers.truncate_after(position);
        self.replication.truncate_after(position);
        self.head = position;
    }
}

/// The tables of a workspace log, shared between the log, which appends to them, and
/// every reading of them.
#[derive(Clone, Debug, Default)]
pub struct Timeline(Arc<RwLock<Tables>>);

impl Timeline {
    /// The tables of a workspace log's state as it is.
    pub fn of(state: &LogState) -> Self {
        let t = Self::default();
        t.rebuild(state);
        t
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Tables> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Tables> {
        self.0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes in what one entry at `position` changed.
    pub fn advance(&self, state: &LogState, touched: &BTreeSet<ResourceId>, position: Position) {
        self.write().apply(state, touched.iter().copied(), position);
    }

    /// Takes in every resource of the state at its position.
    pub fn rebuild(&self, state: &LogState) {
        let mut t = self.write();
        *t = Tables::default();
        t.apply(
            state,
            std::iter::once(state.log).chain(state.ids()),
            state.position,
        );
    }

    pub fn truncate_after(&self, position: Position) {
        self.write().truncate_after(position);
    }

    pub fn head(&self) -> Position {
        self.read().head
    }

    /// The directory at `position`.
    pub fn at(&self, workspace: WorkspaceId, root: ResourceId, position: Position) -> Directory {
        Directory {
            workspace,
            root,
            position,
            timeline: self.clone(),
        }
    }
}

/// The workspace's members, devices, grants and servers at a position of its log.
#[derive(Clone, Debug, Default)]
pub struct Directory {
    pub workspace: WorkspaceId,
    pub root: ResourceId,
    pub position: Position,
    timeline: Timeline,
}

impl Directory {
    /// The directory of a workspace log's state as it is, on its own.
    pub fn from_state(workspace: WorkspaceId, state: &LogState) -> Self {
        Timeline::of(state).at(workspace, state.log, state.position)
    }

    pub fn is_member(&self, member: MemberId) -> bool {
        self.timeline
            .read()
            .members
            .get(&member)
            .and_then(|v| v.at(self.position))
            .is_some()
    }

    /// The member a device writes for, if it is certified and its member is one.
    pub fn device_member(&self, device: DeviceKey) -> Option<MemberId> {
        let t = self.timeline.read();
        let member = *t.devices.get(&device)?.at(self.position)?;
        t.members.get(&member)?.at(self.position).map(|_| member)
    }

    /// The person an agent acts for.
    pub fn acts_for(&self, member: MemberId) -> Option<MemberId> {
        self.timeline
            .read()
            .members
            .get(&member)?
            .at(self.position)?
            .acts_for
    }

    pub fn servers(&self) -> Vec<DeviceKey> {
        self.timeline
            .read()
            .servers
            .at(self.position)
            .cloned()
            .unwrap_or_default()
    }

    pub fn replication(&self) -> usize {
        self.timeline
            .read()
            .replication
            .at(self.position)
            .copied()
            .unwrap_or(2)
    }

    pub fn is_server(&self, device: DeviceKey) -> bool {
        self.timeline
            .read()
            .servers
            .at(self.position)
            .is_some_and(|s| s.contains(&device))
    }

    /// The number of members, for measurements.
    pub fn member_count(&self) -> usize {
        self.timeline
            .read()
            .members
            .values()
            .filter(|v| v.at(self.position).is_some())
            .count()
    }

    /// What the grants decide for `member` invoking `action` on a resource whose ids from
    /// the workspace's root down to itself are `chain`. Only grants on the chain are
    /// looked at, so the cost does not grow with the workspace's other grants.
    pub fn decide(
        &self,
        member: MemberId,
        chain: &[ResourceId],
        resource_type: &ResourceType,
        action: &str,
    ) -> Effect {
        let t = self.timeline.read();
        let Some(info) = t.members.get(&member).and_then(|v| v.at(self.position)) else {
            drop(t);
            return Effect::Deny;
        };
        let Some(last) = chain.len().checked_sub(1) else {
            return Effect::Deny;
        };
        // (depth of the scope, type named, action named, the member's own, effect)
        let mut best: Option<(usize, bool, bool, bool, Effect)> = None;
        for (at, scope) in chain.iter().enumerate() {
            let Some(ids) = t.by_scope.get(scope) else {
                continue;
            };
            for g in ids
                .iter()
                .filter_map(|id| t.grants.get(id)?.at(self.position))
            {
                if g.scope != *scope {
                    continue;
                }
                let own = match &g.who {
                    Grantee::Member(m) if *m == member => true,
                    Grantee::Role(role) if info.roles.contains(role) => false,
                    _ => continue,
                };
                let reaches = match g.depth {
                    Depth::Itself => at == last,
                    Depth::Children => at.saturating_add(1) == last,
                    Depth::Subtree => true,
                };
                if !reaches
                    || g.resource_type
                        .as_ref()
                        .is_some_and(|ty| ty != resource_type)
                    || g.action.as_deref().is_some_and(|a| a != action)
                {
                    continue;
                }
                let rank = (
                    at,
                    g.resource_type.is_some(),
                    g.action.is_some(),
                    own,
                    g.effect,
                );
                if best.as_ref().is_none_or(|b| rank > *b) {
                    best = Some(rank);
                }
            }
        }
        drop(t);
        best.map_or(Effect::Deny, |b| b.4)
    }

    /// The decision for an invocation: an agent needs its own grant and its person's.
    pub fn decide_for(
        &self,
        member: MemberId,
        acting_for: Option<MemberId>,
        chain: &[ResourceId],
        resource_type: &ResourceType,
        action: &str,
    ) -> Effect {
        let own = self.decide(member, chain, resource_type, action);
        match acting_for {
            None => own,
            Some(person) => own.max(self.decide(person, chain, resource_type, action)),
        }
    }

    /// The servers that place `log`: the first `replication` servers by rendezvous hash.
    /// The first is its origin unless an epoch certificate moved it.
    pub fn placement(&self, log: LogId) -> Vec<DeviceKey> {
        let mut scored: Vec<(Hash, DeviceKey)> = self
            .servers()
            .into_iter()
            .map(|s| {
                let mut bytes = log.0.to_vec();
                bytes.extend_from_slice(&s.0);
                (Hash::of("tilo resource-log placement", &bytes), s)
            })
            .collect();
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        scored
            .into_iter()
            .take(self.replication())
            .map(|(_, s)| s)
            .collect()
    }
}

fn device_key(value: &Value) -> Option<DeviceKey> {
    let bytes: [u8; 32] = value.as_bytes()?.try_into().ok()?;
    Some(DeviceKey(bytes))
}

/// The workspace log's directory at every position from where this device started
/// keeping it to its ordered head, so a batch is checked against the grants at its
/// stamp. It reads the workspace log's own timeline.
#[derive(Clone, Debug, Default)]
pub struct Directories {
    workspace: WorkspaceId,
    root: ResourceId,
    timeline: Option<Timeline>,
    first: Position,
    head: Position,
}

impl Directories {
    /// The directory at `position`, when this device has the workspace log that far.
    pub fn at(&self, position: Position) -> Option<Arc<Directory>> {
        let timeline = self.timeline.as_ref()?;
        (position >= self.first && position <= self.head)
            .then(|| Arc::new(timeline.at(self.workspace, self.root, position)))
    }

    pub fn latest(&self) -> Option<Arc<Directory>> {
        self.at(self.head)
    }

    /// Follows the workspace log's timeline, ordered up to `head`.
    pub fn follow(
        &mut self,
        workspace: WorkspaceId,
        root: ResourceId,
        timeline: &Timeline,
        first: Position,
        head: Position,
    ) {
        if self.timeline.is_none() {
            self.first = first;
        }
        self.workspace = workspace;
        self.root = root;
        self.timeline = Some(timeline.clone());
        self.head = head;
    }

    /// Where this device's copy of the grants begins: it got the workspace log as
    /// resources at this position, so it cannot check a batch stamped before it.
    pub fn first(&self) -> Position {
        self.first
    }

    /// The position this device has the workspace log to.
    pub fn head(&self) -> Position {
        self.head
    }
}

/// The workspace's own types' checks, around the apps' code.
pub struct WithWorkspace<'a> {
    pub workspace: WorkspaceId,
    pub apps: &'a dyn Apps,
}

impl Apps for WithWorkspace<'_> {
    fn run(&self, tx: &mut Tx<'_>, verb: &Verb<'_>) -> Result<(), ApplyError> {
        self.apps.run(tx, verb)
    }

    fn check_reads_text(&self, resource_type: &ResourceType) -> bool {
        resource_type.app != APP && self.apps.check_reads_text(resource_type)
    }

    fn check(&self, tx: &Tx<'_>, resource: &Resource) -> Result<(), ApplyError> {
        if resource.resource_type.app != APP {
            return self.apps.check(tx, resource);
        }
        if resource.resource_type == device_type() && !resource.removed {
            let key = resource.value("key").and_then(device_key);
            let member = resource.value("member").and_then(Value::as_member);
            let certificate = resource
                .value("certificate")
                .and_then(Value::as_bytes)
                .and_then(|b| <[u8; 64]>::try_from(b).ok());
            let (Some(key), Some(member), Some(certificate)) = (key, member, certificate) else {
                return refuse("a device needs its key, its member and its certificate");
            };
            if !certificate_valid(
                member,
                self.workspace,
                key,
                &Signature::from_bytes(certificate),
            ) {
                return refuse("the device's certificate is not its member's");
            }
        }
        if resource.resource_type == grant_type()
            && !resource.removed
            && Grant::from_resource(resource).is_none()
        {
            return refuse("a grant needs who, scope, depth and effect");
        }
        Ok(())
    }
}

/// The actions that make a member and certify one of their devices.
pub fn admit(
    identity: &Signer,
    device: DeviceKey,
    workspace: WorkspaceId,
    roles: &[&str],
    keys: (OrderKey, OrderKey),
) -> Vec<Action> {
    let member = identity.member();
    let certificate = certify(identity, workspace, device);
    vec![
        Action::Edit(Edit::Create {
            field: "members".to_owned(),
            key: keys.0,
            resource_type: member_type(),
            fields: vec![
                ("identity".to_owned(), Field::Value(Value::Member(member))),
                (
                    "roles".to_owned(),
                    Field::Set(roles.iter().map(|r| Value::Text((*r).to_owned())).collect()),
                ),
            ],
        }),
        Action::Edit(Edit::Create {
            field: "devices".to_owned(),
            key: keys.1,
            resource_type: device_type(),
            fields: vec![
                (
                    "key".to_owned(),
                    Field::Value(Value::Bytes(device.0.to_vec())),
                ),
                ("member".to_owned(), Field::Value(Value::Member(member))),
                (
                    "certificate".to_owned(),
                    Field::Value(Value::Bytes(certificate.to_bytes().to_vec())),
                ),
            ],
        }),
    ]
}

/// The action that certifies another device of an existing member.
pub fn add_device(
    identity: &Signer,
    device: DeviceKey,
    workspace: WorkspaceId,
    key: OrderKey,
) -> Action {
    let certificate = certify(identity, workspace, device);
    Action::Edit(Edit::Create {
        field: "devices".to_owned(),
        key,
        resource_type: device_type(),
        fields: vec![
            (
                "key".to_owned(),
                Field::Value(Value::Bytes(device.0.to_vec())),
            ),
            (
                "member".to_owned(),
                Field::Value(Value::Member(identity.member())),
            ),
            (
                "certificate".to_owned(),
                Field::Value(Value::Bytes(certificate.to_bytes().to_vec())),
            ),
        ],
    })
}

/// The action that makes a grant.
pub fn grant(grant: &Grant, key: OrderKey) -> Action {
    Action::Edit(Edit::Create {
        field: "grants".to_owned(),
        key,
        resource_type: grant_type(),
        fields: grant.fields(),
    })
}

/// The action that adds a server.
pub fn add_server(device: DeviceKey, key: OrderKey) -> Action {
    Action::Edit(Edit::Create {
        field: "servers".to_owned(),
        key,
        resource_type: server_type(),
        fields: vec![(
            "device".to_owned(),
            Field::Value(Value::Bytes(device.0.to_vec())),
        )],
    })
}

/// The workspace log's first entry: its root, the founder as a member with their device,
/// and the founder's grant on everything.
pub fn found(
    founder: &Signer,
    device: DeviceKey,
    workspace: WorkspaceId,
    root: ResourceId,
    replication: i64,
) -> Action {
    let keys = OrderKey::after_n(None, 3);
    let k = |i: usize| keys.get(i).cloned().unwrap_or_default();
    let mut calls = vec![(
        root,
        Action::Edit(Edit::Start {
            resource_type: workspace_type(),
            ancestors: Vec::new(),
            fields: vec![(
                "replication".to_owned(),
                Field::Value(Value::Int(replication)),
            )],
        }),
    )];
    for a in admit(founder, device, workspace, &["owner"], (k(0), k(0))) {
        calls.push((root, a));
    }
    calls.push((
        root,
        grant(
            &Grant {
                who: Grantee::Role("owner".to_owned()),
                scope: root,
                depth: Depth::Subtree,
                resource_type: None,
                action: None,
                effect: Effect::Allow,
            },
            k(0),
        ),
    ));
    Action::Group(calls)
}
