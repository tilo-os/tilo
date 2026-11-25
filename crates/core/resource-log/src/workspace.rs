//! The workspace log: members, their devices, grants and servers, as resources of the
//! workspace's own log, and the decisions every device derives from them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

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

#[derive(Clone, Debug, Default)]
struct MemberInfo {
    roles: BTreeSet<String>,
    acts_for: Option<MemberId>,
}

/// The workspace's members, devices, grants and servers at a position of its log.
#[derive(Clone, Debug, Default)]
pub struct Directory {
    pub workspace: WorkspaceId,
    pub root: ResourceId,
    pub position: Position,
    members: HashMap<MemberId, MemberInfo>,
    devices: HashMap<DeviceKey, MemberId>,
    grants: Vec<Grant>,
    pub servers: Vec<DeviceKey>,
    pub replication: usize,
}

impl Directory {
    pub fn from_state(workspace: WorkspaceId, state: &LogState) -> Self {
        let mut out = Self {
            workspace,
            root: state.log,
            position: state.position,
            replication: 2,
            ..Self::default()
        };
        if let Some(root) = state.get(state.log)
            && let Some(Value::Int(r)) = root.value("replication")
        {
            out.replication = usize::try_from(*r).unwrap_or(2).max(1);
        }
        for r in state.resources() {
            if state.is_removed(r.id) || r.resource_type.app != APP {
                continue;
            }
            match r.resource_type.name.as_str() {
                "member" => {
                    if let Some(identity) = r.value("identity").and_then(Value::as_member) {
                        let roles = r
                            .field("roles")
                            .and_then(Field::set)
                            .map(|s| {
                                s.iter()
                                    .filter_map(Value::as_text)
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let acts_for = r.value("acts_for").and_then(Value::as_member);
                        out.members.insert(identity, MemberInfo { roles, acts_for });
                    }
                }
                "grant" => {
                    if let Some(g) = Grant::from_resource(r) {
                        out.grants.push(g);
                    }
                }
                _ => {}
            }
        }
        for r in state.resources() {
            if state.is_removed(r.id) || r.resource_type != device_type() {
                continue;
            }
            if let (Some(key), Some(member)) = (
                r.value("key").and_then(device_key),
                r.value("member").and_then(Value::as_member),
            ) && out.members.contains_key(&member)
            {
                out.devices.insert(key, member);
            }
        }
        out.servers = state
            .children(state.log, "servers", 0, usize::MAX)
            .into_iter()
            .filter_map(|id| state.get(id)?.value("device").and_then(device_key))
            .collect();
        out
    }

    pub fn is_member(&self, member: MemberId) -> bool {
        self.members.contains_key(&member)
    }

    /// The member a device writes for, if it is certified.
    pub fn device_member(&self, device: DeviceKey) -> Option<MemberId> {
        self.devices.get(&device).copied()
    }

    /// The person an agent acts for.
    pub fn acts_for(&self, member: MemberId) -> Option<MemberId> {
        self.members.get(&member)?.acts_for
    }

    pub fn is_server(&self, device: DeviceKey) -> bool {
        self.servers.contains(&device)
    }

    /// What the grants decide for `member` invoking `action` on a resource whose ids from
    /// the workspace's root down to itself are `chain`.
    pub fn decide(
        &self,
        member: MemberId,
        chain: &[ResourceId],
        resource_type: &ResourceType,
        action: &str,
    ) -> Effect {
        let Some(info) = self.members.get(&member) else {
            return Effect::Deny;
        };
        let Some(last) = chain.len().checked_sub(1) else {
            return Effect::Deny;
        };
        // (depth of the scope, type named, action named, the member's own, effect)
        let mut best: Option<(usize, bool, bool, bool, Effect)> = None;
        for g in &self.grants {
            let own = match &g.who {
                Grantee::Member(m) => {
                    if *m != member {
                        continue;
                    }
                    true
                }
                Grantee::Role(role) => {
                    if !info.roles.contains(role) {
                        continue;
                    }
                    false
                }
            };
            let Some(at) = chain.iter().rposition(|id| *id == g.scope) else {
                continue;
            };
            let reaches = match g.depth {
                Depth::Itself => at == last,
                Depth::Children => at.saturating_add(1) == last,
                Depth::Subtree => true,
            };
            if !reaches {
                continue;
            }
            if g.resource_type.as_ref().is_some_and(|t| t != resource_type) {
                continue;
            }
            if g.action.as_deref().is_some_and(|a| a != action) {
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
            .servers
            .iter()
            .map(|s| {
                let mut bytes = log.0.to_vec();
                bytes.extend_from_slice(&s.0);
                (Hash::of("tilo resource-log placement", &bytes), *s)
            })
            .collect();
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        scored
            .into_iter()
            .take(self.replication)
            .map(|(_, s)| s)
            .collect()
    }
}

fn device_key(value: &Value) -> Option<DeviceKey> {
    let bytes: [u8; 32] = value.as_bytes()?.try_into().ok()?;
    Some(DeviceKey(bytes))
}

/// The workspace log's directories at every position since this device started keeping
/// it, so a batch is checked against the grants at its stamp.
#[derive(Clone, Debug, Default)]
pub struct Directories {
    by_position: BTreeMap<Position, Arc<Directory>>,
}

impl Directories {
    pub fn at(&self, position: Position) -> Option<Arc<Directory>> {
        self.by_position
            .range(..=position)
            .next_back()
            .map(|(_, d)| Arc::clone(d))
    }

    pub fn latest(&self) -> Option<Arc<Directory>> {
        self.by_position.values().next_back().cloned()
    }

    pub fn record(&mut self, directory: Directory) {
        self.by_position
            .insert(directory.position, Arc::new(directory));
    }

    /// Forgets directories older than `position`, keeping the one in force there.
    pub fn prune(&mut self, position: Position) {
        let keep = self
            .by_position
            .range(..=position)
            .next_back()
            .map(|(p, _)| *p);
        if let Some(keep) = keep {
            self.by_position = self.by_position.split_off(&keep);
        }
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
