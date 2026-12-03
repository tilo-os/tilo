//! Effect classes and what each declaration can reach, computed from the IR facts.
//!
//! An action is *Read* if it changes nothing, *Outside* if it reaches outside Tilo (itself or through an
//! action it calls), and *Undoable* otherwise. For every action and view the metadata lists the actions
//! it can reach, its own and other packages', each with its class. Granting, keeping and updating code
//! are decided against that list (authority.md).
//!
//! [`Effect`] is the other axis: what a body reads that a replay cannot compute again, which its `uses`
//! clause declares and its invocation records.

use crate::ir::{ActionRef, FuncKind, Module};
use crate::meta::Reach;
use crate::types::EffectClass;
use std::collections::{BTreeMap, BTreeSet};

/// What an action reads that a replay cannot compute again: what its `uses` clause declares and what its
/// invocation records (convergence.md, "Actions").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Effect {
    Web,
    Random,
    Time,
    /// A person told something: `notify(...)` reaches their device, which a replay cannot take back.
    Notify,
    /// The person's clipboard: a copy reaches their device, and a paste reads what is on it now.
    Clipboard,
    /// An image's pixels: its container's metadata, the crop, turn, resize and encode a program
    /// applies, and the preview cache this device keeps. Decoded and encoded off the frame.
    Image,
    /// The page the window shows: what it reads and what was done in it, which a replay cannot
    /// compute again.
    Page,
    /// The device's own files, read or changed through `File`'s folder calls: what a disk holds
    /// now, which no replay can compute again.
    Files,
    /// The code of this moment from a vault item's seed (`vault.code`): a reading of the clock
    /// taken where the seed is, which a view shows and never records.
    Secret,
    /// A check the project's host approved, run by its id (`engine.check`): what the commands
    /// observed is the host's, which no replay can compute again. An action that runs one is the
    /// app's `run-approved-check`, and runs as a job its invoker can follow and stop.
    Check,
    /// A shell the device's shell runtime runs, which the device opens for the app on its own
    /// connection: what the app's package declares it may open (`shells`), and what a replay
    /// cannot open again.
    Shell,
}

impl Effect {
    pub const ALL: &'static [Self] = &[
        Self::Web,
        Self::Random,
        Self::Time,
        Self::Notify,
        Self::Clipboard,
        Self::Image,
        Self::Page,
        Self::Files,
        Self::Secret,
        Self::Check,
        Self::Shell,
    ];

    pub const fn word(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Random => "random",
            Self::Time => "time",
            Self::Notify => "notify",
            Self::Clipboard => "clipboard",
            Self::Image => "image",
            Self::Page => "page",
            Self::Files => "files",
            Self::Secret => "secret",
            Self::Check => "check",
            Self::Shell => "shell",
        }
    }

    pub const fn what(self) -> &'static str {
        match self {
            Self::Web => "a service outside Tilo",
            Self::Random => "a draw",
            Self::Time => "the clock and the person's zone",
            Self::Notify => "telling a person something",
            Self::Clipboard => "the person's clipboard",
            Self::Image => "the device's image decoders and its preview cache",
            Self::Page => "the page this window shows",
            Self::Files => "the files on this device",
            Self::Secret => "the code a vault item's seed makes now",
            Self::Check => "a check the project's host approved",
            Self::Shell => "a shell on the workspace's machine",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|e| e.word() == name)
    }
}

/// The effects `funcs` reach: each function's own, and those of the code it calls, iterated to a fixed
/// point. An action that calls another runs it as its own change, so its effects are not this action's;
/// what it calls is decided on its own (see [`analyze`]).
pub fn reached(funcs: &[crate::ir::Func]) -> Vec<BTreeSet<Effect>> {
    let mut out: Vec<BTreeSet<Effect>> = funcs.iter().map(|f| f.facts.effects.clone()).collect();
    loop {
        let mut changed = false;
        for (i, f) in funcs.iter().enumerate() {
            let callees = f.facts.calls.iter();
            for callee in callees {
                let Some(there) = out.get(*callee).cloned() else {
                    continue;
                };
                for e in there {
                    if let Some(slot) = out.get_mut(i)
                        && slot.insert(e)
                    {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return out;
        }
    }
}

pub struct Effects {
    pub class: Vec<EffectClass>,
    /// Whether each action leaves the system for good, itself or through an own action it
    /// invokes ([`crate::meta::ActionMeta::leaves`]).
    pub leaves: Vec<bool>,
    pub reaches: Vec<Vec<Reach>>,
    /// Whether each action's body invokes another action, itself included: what a run journals for,
    /// because a call can wait for a person and the run then runs again from its start.
    pub invokes: Vec<bool>,
    /// Whether each action waits on a job, itself or through what it calls or an own action it
    /// invokes ([`crate::meta::ActionMeta::waits`]).
    pub waits: Vec<bool>,
    /// Whether each action calls an action by an address it builds as it runs, itself or through
    /// an own action it invokes ([`crate::meta::ActionMeta::calls_by_address`]).
    pub calls_by_address: Vec<bool>,
}

/// Whether each action calls by an address built as it runs ([`crate::ir::Facts::calls_by_address`]),
/// itself or through an own action it invokes: its class says what it does itself and what it
/// calls by name, and what such a call changes is decided where it is admitted.
fn calls_by_address(m: &Module) -> Vec<bool> {
    let mut out: Vec<bool> = m.funcs.iter().map(|f| f.facts.calls_by_address).collect();
    loop {
        let mut changed = false;
        for (i, f) in m.funcs.iter().enumerate() {
            if out.get(i) == Some(&true) {
                continue;
            }
            let through = f
                .facts
                .calls
                .iter()
                .copied()
                .chain(
                    f.facts
                        .invokes
                        .iter()
                        .filter(|a| a.own)
                        .filter_map(|a| a.func),
                )
                .any(|g| out.get(g).copied().unwrap_or(false));
            if through {
                if let Some(slot) = out.get_mut(i) {
                    *slot = true;
                }
                changed = true;
            }
        }
        if !changed {
            return out;
        }
    }
}

/// Whether each function waits on a job: its body calls `engine.wait`, or a function it calls or
/// an own action it invokes does.
fn waits(m: &Module) -> Vec<bool> {
    let mut out: Vec<bool> = m.funcs.iter().map(|f| f.facts.waits).collect();
    loop {
        let mut changed = false;
        for (i, f) in m.funcs.iter().enumerate() {
            if out.get(i) == Some(&true) {
                continue;
            }
            let through = f
                .facts
                .calls
                .iter()
                .copied()
                .chain(
                    f.facts
                        .invokes
                        .iter()
                        .filter(|a| a.own)
                        .filter_map(|a| a.func),
                )
                .any(|g| out.get(g).copied().unwrap_or(false));
            if through {
                if let Some(slot) = out.get_mut(i) {
                    *slot = true;
                }
                changed = true;
            }
        }
        if !changed {
            return out;
        }
    }
}

type ReachMap = BTreeMap<(String, String), Reach>;

fn func_id(export: &str) -> &str {
    export.get(2..).unwrap_or(export)
}

pub fn analyze(m: &Module, app: &str) -> Effects {
    let n = m.funcs.len();
    let mut class = vec![EffectClass::Read; n];
    let mut leaves: Vec<bool> = m.funcs.iter().map(|f| f.facts.leaves).collect();
    loop {
        let mut changed = false;
        for (i, f) in m.funcs.iter().enumerate() {
            if f.kind != FuncKind::Action {
                continue;
            }
            let mut c = if f.facts.outside {
                EffectClass::Outside
            } else if f.facts.mutates {
                EffectClass::Undoable
            } else {
                EffectClass::Read
            };
            // An action reaches what it calls: the invocations are what its change makes of them, so its
            // class is at least theirs.
            for a in &f.facts.invokes {
                c = c.max(ref_class(a, &class));
            }
            if class.get(i).copied() != Some(c) {
                if let Some(slot) = class.get_mut(i) {
                    *slot = c;
                }
                changed = true;
            }
            // An own action it invokes that leaves the system leaves it through this one too: a
            // press of it confirms the whole. A foreign one confirms at its own step.
            let through = f
                .facts
                .invokes
                .iter()
                .filter(|a| a.own)
                .filter_map(|a| a.func)
                .any(|g| leaves.get(g).copied().unwrap_or(false));
            if through && leaves.get(i) == Some(&false) {
                if let Some(slot) = leaves.get_mut(i) {
                    *slot = true;
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut reaches: Vec<ReachMap> = vec![ReachMap::new(); n];
    // Actions reach themselves and what they call; views reach what their buttons apply and what the
    // views they call reach. Iterate to a fixed point.
    loop {
        let mut changed = false;
        for (i, f) in m.funcs.iter().enumerate() {
            let mut add: Vec<Reach> = Vec::new();
            match f.kind {
                FuncKind::Action => {
                    add.push(entry_of_func(
                        app,
                        f.name.as_str(),
                        &f.export,
                        class.get(i).copied().unwrap_or(EffectClass::Read),
                    ));
                    // What an action calls runs as its own action, decided on its own: it is a step of the
                    // run, not of this action's change.
                    for a in &f.facts.invokes {
                        add.extend(reach_of(a, &class, &reaches, app));
                    }
                }
                FuncKind::View | FuncKind::Block => {
                    for a in &f.facts.action_values {
                        add.extend(reach_of(a, &class, &reaches, app));
                    }
                    for v in &f.facts.views {
                        add.extend(
                            reaches
                                .get(*v)
                                .map(|r| r.values().cloned().collect::<Vec<_>>())
                                .unwrap_or_default(),
                        );
                    }
                }
                FuncKind::Fn | FuncKind::Guard | FuncKind::Applies => {}
            }
            let Some(map) = reaches.get_mut(i) else {
                continue;
            };
            for r in add {
                if map.insert((r.app.clone(), r.action.clone()), r).is_none() {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let invokes = m
        .funcs
        .iter()
        .map(|f| {
            f.kind == FuncKind::Action && (!f.facts.invokes.is_empty() || f.facts.calls_by_address)
        })
        .collect();
    Effects {
        class,
        leaves,
        reaches: reaches
            .into_iter()
            .map(|m| m.into_values().collect())
            .collect(),
        invokes,
        waits: waits(m),
        calls_by_address: calls_by_address(m),
    }
}

fn ref_class(a: &ActionRef, class: &[EffectClass]) -> EffectClass {
    match (a.own, a.func) {
        (true, Some(f)) => class.get(f).copied().unwrap_or(EffectClass::Read),
        _ => a.foreign_class.unwrap_or(EffectClass::Undoable),
    }
}

fn entry_of_func(app: &str, name: &str, export: &str, class: EffectClass) -> Reach {
    Reach {
        app: app.to_string(),
        action: func_id(export).to_string(),
        name: name.to_string(),
        class,
        own: true,
    }
}

/// The action itself, plus everything an own one reaches.
fn reach_of(a: &ActionRef, class: &[EffectClass], reaches: &[ReachMap], app: &str) -> Vec<Reach> {
    let mut out = vec![Reach {
        app: a.app.clone(),
        action: a.id.clone(),
        name: a.name.clone(),
        class: ref_class(a, class),
        own: a.own && a.app == app,
    }];
    if let (true, Some(f)) = (a.own, a.func) {
        out.extend(
            reaches
                .get(f)
                .map(|r| r.values().cloned().collect::<Vec<_>>())
                .unwrap_or_default(),
        );
    }
    out
}
