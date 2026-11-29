//! A control whose conversion reads the window's offered actions differently is built again.

use std::collections::HashSet;

use super::UiNode;

/// What the window's offered actions changed since its widgets were converted from them: the
/// controls a conversion reads differently now, which the next reconcile builds again, and the
/// nodes above them, which it walks into to reach them. Empty when nothing a conversion reads
/// changed.
#[derive(Debug, Default)]
pub(crate) struct Rebound {
    /// The keys of the controls that run an action differently now, as the composed tree names
    /// them: each is built again in its place.
    controls: HashSet<String>,
    /// The keys of the nodes above those controls, which the reconcile walks into; what they hold
    /// stays as it stands.
    above: HashSet<String>,
}

impl Rebound {
    /// Whether the node `key` is a control to build again, or leads to one.
    pub(crate) fn holds(&self, key: &str) -> bool {
        self.controls.contains(key) || self.above.contains(key)
    }

    /// Whether the node `key` is a control to build again.
    pub(crate) fn rebuilds(&self, key: &str) -> bool {
        self.controls.contains(key)
    }

    /// Whether `node` is a control to build again, or any node under it is, or leads to one.
    pub(crate) fn holds_below(&self, node: &UiNode) -> bool {
        self.holds(&node.key) || node.children.iter().any(|child| self.holds_below(child))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.controls.is_empty()
    }
}

/// The controls in `tree` whose conversion reads the actions `after` differently than it read the
/// actions `before`, and the nodes above them: `None` when none does.
pub(crate) fn rebound(
    before: &mut crate::adapter::Published,
    after: &crate::adapter::Adapter,
    tree: &UiNode,
) -> Option<Rebound> {
    let mut out = Rebound::default();
    collect(before, after, tree, &mut out);
    (!out.is_empty()).then_some(out)
}

/// [`rebound`] of `node`: whether it holds a control to build again, or leads to one.
fn collect(
    before: &mut crate::adapter::Published,
    after: &crate::adapter::Adapter,
    node: &UiNode,
    out: &mut Rebound,
) -> bool {
    let mut leads = false;
    for child in &node.children {
        leads |= collect(before, after, child, out);
    }
    if before.conversion_of(node) != after.conversion_of(node) {
        out.controls.insert(node.key.clone());
        leads = true;
    }
    if leads {
        out.above.insert(node.key.clone());
    }
    leads
}
