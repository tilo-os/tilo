//! A workspace on a simulated network: servers and devices exchanging messages in order,
//! with devices that can be cut off, and bytes counted per receiver.

#![allow(dead_code, reason = "each test file uses part of the harness")]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use resource_log::action::{ApplyError, Apps, Edit, NoApps, Tx, Verb, refuse};
use resource_log::id::{DeviceKey, LogId, ResourceId, Signer, WorkspaceId};
use resource_log::log::{Invocation, Keeps};
use resource_log::node::{Identity, Node};
use resource_log::state::{Field, Resource, ResourceType};
use resource_log::store::MemStore;
use resource_log::sync::{Message, Want};
use resource_log::value::{OrderKey, Value};
use resource_log::workspace::{self, Depth, Effect, Grant, Grantee};
use resource_log::{Action, Unsealed};

pub const WS: WorkspaceId = WorkspaceId([7; 16]);

pub fn ws_root() -> ResourceId {
    ResourceId::named("workspace")
}

pub struct Net {
    pub nodes: BTreeMap<DeviceKey, Node>,
    pub down: BTreeSet<DeviceKey>,
    pub received: BTreeMap<DeviceKey, u64>,
    pub delivered: u64,
    queue: VecDeque<(DeviceKey, DeviceKey, Message)>,
}

impl Net {
    pub fn new() -> Self {
        Self {
            nodes: BTreeMap::new(),
            down: BTreeSet::new(),
            received: BTreeMap::new(),
            delivered: 0,
            queue: VecDeque::new(),
        }
    }

    pub fn add(&mut self, node: Node) -> DeviceKey {
        let key = node.key();
        self.nodes.insert(key, node);
        key
    }

    pub fn node(&mut self, key: DeviceKey) -> &mut Node {
        self.nodes.get_mut(&key).expect("no such node")
    }

    pub fn get(&self, key: DeviceKey) -> &Node {
        self.nodes.get(&key).expect("no such node")
    }

    fn collect(&mut self) {
        for (key, node) in &mut self.nodes {
            for (to, m) in node.take_outbox() {
                self.queue.push_back((*key, to, m));
            }
        }
    }

    /// Delivers messages until none are left.
    pub fn run(&mut self) {
        self.collect();
        let mut steps = 0_u64;
        let mut recent = VecDeque::new();
        while let Some((from, to, m)) = self.queue.pop_front() {
            steps += 1;
            if steps > 2_000_000 {
                let mut seen = Vec::new();
                for (f, t, m) in recent.iter().chain(self.queue.iter().take(4)) {
                    let d = format!("{m:?}");
                    seen.push(format!(
                        "{} -> {}: {}",
                        self.name(*f),
                        self.name(*t),
                        d.get(..d.len().min(160)).unwrap_or("")
                    ));
                }
                let rejected: Vec<_> = self
                    .nodes
                    .values()
                    .flat_map(|n| n.rejected.iter().map(|r| format!("{r:?}")))
                    .take(5)
                    .collect();
                panic!(
                    "the network does not settle:\n{}\nrejected: {rejected:?}",
                    seen.join("\n")
                );
            }
            if self.down.contains(&from) || self.down.contains(&to) {
                continue;
            }
            if steps > 1_999_980 {
                recent.push_back((from, to, m.clone()));
            }
            *self.received.entry(to).or_default() += m.bytes().len() as u64;
            self.delivered += 1;
            if let Some(node) = self.nodes.get_mut(&to) {
                node.handle(from, m);
                for (next, m) in node.take_outbox() {
                    self.queue.push_back((to, next, m));
                }
            }
        }
        let rejected: Vec<_> = self
            .nodes
            .values()
            .flat_map(|n| n.rejected.iter().map(|r| format!("{r:?}")))
            .take(5)
            .collect();
        assert!(rejected.is_empty(), "rejected batches: {rejected:?}");
    }

    fn name(&self, key: DeviceKey) -> String {
        self.nodes
            .keys()
            .position(|k| *k == key)
            .map_or_else(|| "?".to_owned(), |i| format!("n{i}"))
    }

    pub fn bytes_to(&self, key: DeviceKey) -> u64 {
        self.received.get(&key).copied().unwrap_or(0)
    }
}

/// A person with an identity key and devices.
pub struct Person {
    pub identity: Arc<Signer>,
    pub name: String,
}

impl Person {
    pub fn new(name: &str) -> Self {
        Self {
            identity: Arc::new(Signer::named(&format!("{name}-identity"))),
            name: name.to_owned(),
        }
    }

    pub fn device_signer(&self, n: u32) -> Arc<Signer> {
        Arc::new(Signer::named(&format!("{}-device-{n}", self.name)))
    }
}

pub fn identity(
    signer: Arc<Signer>,
    member: resource_log::MemberId,
    apps: Arc<dyn Apps>,
) -> Identity {
    Identity {
        signer,
        member,
        workspace: WS,
        workspace_log: ws_root(),
        apps,
        sealer: Arc::new(Unsealed),
    }
}

/// A workspace: its founder's laptop, and servers that are the founder's devices.
pub struct World {
    pub net: Net,
    pub founder: Person,
    pub laptop: DeviceKey,
    pub servers: Vec<DeviceKey>,
    pub apps: Arc<dyn Apps>,
    keys: u32,
}

impl World {
    pub fn new(servers: usize, replication: i64) -> Self {
        Self::with_apps(servers, replication, Arc::new(NoApps))
    }

    pub fn with_apps(servers: usize, replication: i64, apps: Arc<dyn Apps>) -> Self {
        let founder = Person::new("ada");
        let mut net = Net::new();
        let server_signers: Vec<Arc<Signer>> = (0..servers)
            .map(|i| Arc::new(Signer::named(&format!("server-{i}"))))
            .collect();
        let first = server_signers[0].device();
        for s in &server_signers {
            net.add(Node::server(
                identity(Arc::clone(s), founder.identity.member(), Arc::clone(&apps)),
                vec![first],
                Box::new(MemStore::default()),
            ));
        }
        let laptop_signer = founder.device_signer(0);
        let laptop = net.add(Node::device(
            identity(
                Arc::clone(&laptop_signer),
                founder.identity.member(),
                Arc::clone(&apps),
            ),
            vec![first],
        ));
        let mut world = Self {
            net,
            founder,
            laptop,
            servers: server_signers.iter().map(|s| s.device()).collect(),
            apps,
            keys: 10,
        };
        world
            .net
            .node(laptop)
            .invoke(
                ws_root(),
                Invocation::new(
                    ws_root(),
                    workspace::found(&world.founder.identity, laptop, WS, ws_root(), replication),
                ),
            )
            .expect("found");
        let mut calls = Vec::new();
        for s in &server_signers {
            let key = world.key();
            calls.push((
                ws_root(),
                workspace::add_device(&world.founder.identity, s.device(), WS, key),
            ));
            calls.push((ws_root(), workspace::add_server(s.device(), world.key())));
        }
        world
            .net
            .node(laptop)
            .invoke(ws_root(), Invocation::new(ws_root(), Action::Group(calls)))
            .expect("servers");
        world.net.run();
        world
    }

    /// A fresh order key after every one handed out so far.
    pub fn key(&mut self) -> OrderKey {
        self.keys += 1;
        OrderKey(vec![
            200,
            (self.keys >> 8) as u8,
            (self.keys & 0xff) as u8 | 1,
        ])
    }

    /// Adds a person as a member with `roles`, and one device of theirs, returning it.
    pub fn admit(&mut self, person: &Person, roles: &[&str], device: u32) -> DeviceKey {
        let signer = person.device_signer(device);
        let key = signer.device();
        let keys = (self.key(), self.key());
        let calls = workspace::admit(&person.identity, key, WS, roles, keys)
            .into_iter()
            .map(|a| (ws_root(), a))
            .collect();
        self.net
            .node(self.laptop)
            .invoke(ws_root(), Invocation::new(ws_root(), Action::Group(calls)))
            .expect("admit");
        self.net.run();
        self.start_device(person, device)
    }

    /// Certifies another device of a member and starts it.
    pub fn add_device(&mut self, person: &Person, device: u32) -> DeviceKey {
        let key = self.key();
        let add = workspace::add_device(
            &person.identity,
            person.device_signer(device).device(),
            WS,
            key,
        );
        self.net
            .node(self.laptop)
            .invoke(ws_root(), Invocation::new(ws_root(), add))
            .expect("add device");
        self.net.run();
        self.start_device(person, device)
    }

    /// Starts a device of a member, following the workspace log.
    pub fn start_device(&mut self, person: &Person, device: u32) -> DeviceKey {
        let signer = person.device_signer(device);
        let first = self.servers[0];
        let key = self.net.add(Node::device(
            identity(signer, person.identity.member(), Arc::clone(&self.apps)),
            vec![first],
        ));
        self.net.node(key).join();
        self.net.run();
        key
    }

    /// Grants a role `effect` on everything below `scope`.
    pub fn grant(
        &mut self,
        who: Grantee,
        scope: ResourceId,
        depth: Depth,
        action: Option<&str>,
        effect: Effect,
    ) {
        let g = Grant {
            who,
            scope,
            depth,
            resource_type: None,
            action: action.map(str::to_owned),
            effect,
        };
        let key = self.key();
        self.net
            .node(self.laptop)
            .invoke(
                ws_root(),
                Invocation::new(ws_root(), workspace::grant(&g, key)),
            )
            .expect("grant");
        self.net.run();
    }

    /// Starts a log with a root of `resource_type` under the workspace's root, on `device`.
    pub fn start(
        &mut self,
        device: DeviceKey,
        name: &str,
        resource_type: ResourceType,
        fields: Vec<(String, Field)>,
    ) -> LogId {
        let log = ResourceId::named(name);
        let edit = Edit::Start {
            resource_type,
            ancestors: vec![ws_root()],
            fields,
        };
        self.net
            .node(device)
            .invoke(log, Invocation::edit(log, edit))
            .expect("start");
        self.net.run();
        log
    }

    pub fn origin_of(&self, log: LogId) -> DeviceKey {
        self.net.get(self.laptop).placement(log)[0]
    }
}

pub fn doc_type() -> ResourceType {
    ResourceType::new("docs", "document")
}

pub fn paragraph_type() -> ResourceType {
    ResourceType::new("docs", "paragraph")
}

pub fn text_field(name: &str) -> (String, Field) {
    (
        name.to_owned(),
        Field::Text(resource_log::text::Text::default()),
    )
}

/// Text of a resource's field on a node.
pub fn text_of(node: &Node, log: LogId, id: ResourceId, field: &str) -> String {
    node.resource(log, id)
        .and_then(|r| r.text(field))
        .map(resource_log::text::Text::content)
        .unwrap_or_default()
}

/// The edit that types `s` at visible index `at` of a text field, as a device sees it.
pub fn type_at(node: &Node, log: LogId, id: ResourceId, field: &str, at: usize, s: &str) -> Edit {
    let text = node.resource(log, id).and_then(|r| r.text(field));
    let after = if at == 0 {
        None
    } else {
        text.and_then(|t| t.id_at(at - 1))
    };
    Edit::Splice {
        field: field.to_owned(),
        after,
        text: s.to_owned(),
        delete: Vec::new(),
    }
}

/// Every resource of a log a node keeps, for comparing two nodes.
pub fn snapshot(node: &Node, log: LogId) -> BTreeMap<ResourceId, Resource> {
    node.log(log)
        .map(|l| l.state().resources().map(|r| (r.id, r.clone())).collect())
        .unwrap_or_default()
}

/// Workshops whose attendees may not outnumber their seats.
pub struct Workshops;

impl Apps for Workshops {
    fn run(&self, tx: &mut Tx<'_>, verb: &Verb<'_>) -> Result<(), ApplyError> {
        match (verb.app, verb.name) {
            ("events", "attend") => {
                let who = verb.args.get("who").cloned().unwrap_or_default();
                tx.edit(
                    verb.target,
                    &Edit::Insert {
                        field: "attendees".to_owned(),
                        value: who,
                    },
                )
            }
            _ => refuse("no such verb"),
        }
    }

    fn check(&self, _tx: &Tx<'_>, r: &Resource) -> Result<(), ApplyError> {
        if r.resource_type == ResourceType::new("events", "workshop") {
            let seats = r.value("seats").and_then(Value::as_int).unwrap_or(0);
            let taken = r
                .field("attendees")
                .and_then(Field::set)
                .map_or(0, |s| s.len() as i64);
            if taken > seats {
                return refuse("the workshop is full");
            }
        }
        Ok(())
    }
}

pub fn keeps_part() -> Keeps {
    Keeps::Part(BTreeSet::new())
}

pub fn want_children(parent: ResourceId, field: &str, limit: u32) -> Want {
    Want::Children {
        parent,
        field: field.to_owned(),
        skip: 0,
        limit,
    }
}

#[path = "tcp.rs"]
pub mod tcp;
