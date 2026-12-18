//! What changed between two inspection snapshots, as a patch a mirror of the older one applies to
//! become the newer one. A host that mirrors the semantics tree (the browser page's accessibility DOM)
//! needs only what changed: while typing that is the edited field and its caret, not the whole window's
//! hundreds of nodes.
use super::{InspectionNode, InspectionSnapshot};
use serde::Serialize;
use std::hash::{Hash, Hasher};
use tilo_ui_base::a11y::AccessNode;

/// How much of a tree a patch carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InspectionPatchStats {
    /// Nodes whose own fields the patch sends again.
    pub changed: usize,
    /// Nodes the patch sends whole: new to the tree, with all they contain.
    pub added: usize,
    /// Nodes the patch removes, with all they contain.
    pub removed: usize,
}

impl InspectionPatchStats {
    /// Whether the patch changes nothing in the nodes (the snapshot's focus owner and viewport are
    /// compared apart).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed == 0 && self.added == 0 && self.removed == 0
    }
}

/// Write the operations that turn `old` into `new` to `out`, as a JSON array (see the module
/// documentation), and say how much they carry.
pub fn write_inspection_patch(
    old: &InspectionSnapshot,
    new: &mut InspectionSnapshot,
    out: &mut Vec<u8>,
) -> InspectionPatchStats {
    let mut writer = Writer {
        out,
        path: vec![Step::Root],
        first: true,
        stats: InspectionPatchStats::default(),
    };
    writer.out.push(b'[');
    InspectionNode::diff(&mut writer, &old.root, &mut new.root);
    writer.out.push(b']');
    writer.stats
}

#[derive(Clone, Copy)]
enum Step {
    Root,
    Semantics,
    Child(usize),
}

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    path: Vec<Step>,
    first: bool,
    stats: InspectionPatchStats,
}

impl Writer<'_> {
    fn start(&mut self, kind: &str) {
        if !self.first {
            self.out.push(b',');
        }
        self.first = false;
        self.out.extend_from_slice(b"{\"p\":[");
        for (index, step) in self.path.iter().enumerate() {
            if index > 0 {
                self.out.push(b',');
            }
            match step {
                Step::Root => self.out.extend_from_slice(b"\"root\""),
                Step::Semantics => self.out.extend_from_slice(b"\"s\""),
                Step::Child(child) => self.out.extend_from_slice(child.to_string().as_bytes()),
            }
        }
        self.out.extend_from_slice(b"],\"");
        self.out.extend_from_slice(kind.as_bytes());
        self.out.extend_from_slice(b"\":");
    }

    fn value(&mut self, value: &impl Serialize) {
        if serde_json::to_writer(&mut *self.out, value).is_err() {
            self.out.extend_from_slice(b"null");
        }
    }

    fn own(&mut self, node: &impl Serialize) {
        self.start("own");
        self.value(node);
        self.out.push(b'}');
        self.stats.changed += 1;
    }

    fn full(&mut self, value: &impl Serialize, nodes: usize) {
        self.start("full");
        self.value(value);
        self.out.push(b'}');
        self.stats.added += nodes;
    }

    fn splice<T: Node>(&mut self, at: usize, removed: &[T], added: &[T]) {
        self.start("splice");
        self.out
            .extend_from_slice(format!("[{at},{},", removed.len()).as_bytes());
        self.value(&added);
        self.out.extend_from_slice(b"]}");
        self.stats.removed += removed.iter().map(Node::count).sum::<usize>();
        self.stats.added += added.iter().map(Node::count).sum::<usize>();
    }

    fn child<T: Node>(&mut self, index: usize, old: &T, new: &mut T) {
        self.path.push(Step::Child(index));
        T::diff(self, old, new);
        self.path.pop();
    }

    /// Match each new child to the old child of the same identity, in order:
    /// what is left over is spliced, and the matched pairs are compared. A
    /// list that lost or gained a few items in its middle carries only those,
    /// not everything from the first change to the last.
    fn list<T: Node>(&mut self, old: &[T], new: &mut [T]) {
        // The usual list is every child where it was: compare them in place
        // without pairing anything.
        if old.len() == new.len() && old.iter().zip(new.iter()).all(|(a, b)| a.same(b)) {
            for index in 0..new.len() {
                self.child(index, &old[index], &mut new[index]);
            }
            return;
        }
        let mut buckets: std::collections::HashMap<u64, Vec<usize>> =
            std::collections::HashMap::new();
        for (index, item) in old.iter().enumerate() {
            buckets.entry(item.identity()).or_default().push(index);
        }
        // Where in its bucket each identity's search left off, and the first
        // old child still free to match.
        let mut reached: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
        let mut cursor = 0;
        let mut matched = vec![None; new.len()];
        for (index, item) in new.iter().enumerate() {
            let identity = item.identity();
            let bucket = buckets.get(&identity);
            let mut position = reached.get(&identity).copied().unwrap_or(0);
            while let Some(candidate) = bucket.and_then(|bucket| bucket.get(position)).copied() {
                if candidate >= cursor && item.same(&old[candidate]) {
                    matched[index] = Some(candidate);
                    cursor = candidate + 1;
                    position += 1;
                    break;
                }
                position += 1;
            }
            reached.insert(identity, position);
        }
        let mut next_old = 0;
        let mut index = 0;
        while index < new.len() {
            if let Some(old_index) = matched[index] {
                if next_old < old_index {
                    self.splice(index, &old[next_old..old_index], &[]);
                }
                next_old = old_index + 1;
                self.child(index, &old[old_index], &mut new[index]);
                index += 1;
            } else {
                let start = index;
                while index < new.len() && matched[index].is_none() {
                    index += 1;
                }
                let end_old = matched.get(index).copied().flatten().unwrap_or(old.len());
                self.splice(start, &old[next_old..end_old], &new[start..index]);
                next_old = end_old;
            }
        }
        if next_old < old.len() {
            self.splice(new.len(), &old[next_old..], &[]);
        }
    }
}

trait Node: Serialize {
    fn same(&self, other: &Self) -> bool;
    /// A hash of exactly what [`Self::same`] compares, so children are paired
    /// without comparing every pair.
    fn identity(&self) -> u64;
    fn count(&self) -> usize;
    fn diff(writer: &mut Writer<'_>, old: &Self, new: &mut Self);
}

impl Node for AccessNode {
    fn same(&self, other: &Self) -> bool {
        self.role == other.role
            && self.key == other.key
            && self.semantic_key == other.semantic_key
            && self.action_target == other.action_target
    }

    fn identity(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        self.role.hash(&mut hasher);
        self.key.hash(&mut hasher);
        self.semantic_key.hash(&mut hasher);
        self.action_target.hash(&mut hasher);
        hasher.finish()
    }

    fn count(&self) -> usize {
        1 + self.children.iter().map(Node::count).sum::<usize>()
    }

    fn diff(writer: &mut Writer<'_>, old: &Self, new: &mut Self) {
        if !access_own_eq(old, new) {
            let children = std::mem::take(&mut new.children);
            writer.own(&*new);
            new.children = children;
        }
        writer.list(&old.children, &mut new.children);
    }
}

impl Node for InspectionNode {
    fn same(&self, other: &Self) -> bool {
        self.path == other.path && self.widget == other.widget
    }

    fn identity(&self) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        self.path.hash(&mut hasher);
        self.widget.hash(&mut hasher);
        hasher.finish()
    }

    fn count(&self) -> usize {
        1 + self.semantics.as_ref().map_or(0, Node::count)
            + self.children.iter().map(Node::count).sum::<usize>()
    }

    fn diff(writer: &mut Writer<'_>, old: &Self, new: &mut Self) {
        if !inspection_own_eq(old, new) {
            let children = std::mem::take(&mut new.children);
            let semantics = new.semantics.take();
            writer.own(&*new);
            new.children = children;
            new.semantics = semantics;
        }
        writer.path.push(Step::Semantics);
        match (&old.semantics, &mut new.semantics) {
            (Some(old), Some(new)) => AccessNode::diff(writer, old, new),
            (None, None) => {}
            (old, new) => {
                writer.stats.removed += old.as_ref().map_or(0, Node::count);
                writer.full(&*new, new.as_ref().map_or(0, Node::count));
            }
        }
        writer.path.pop();
        writer.list(&old.children, &mut new.children);
    }
}

/// Whether two semantic nodes say the same apart from their children. Every field is named, so a new
/// one cannot be missed here.
fn access_own_eq(a: &AccessNode, b: &AccessNode) -> bool {
    let AccessNode {
        role,
        semantic_key,
        action_target,
        name,
        title,
        name_found,
        description,
        placeholder,
        value,
        value_length,
        text_selection,
        state,
        live,
        set_size,
        pos_in_set,
        level,
        key,
        bounds,
        children: _,
        interface_name: _,
        role_description,
        item,
        action,
        press,
        carries_out,
        icon,
        drawn,
        block_face,
        numeric_range,
    } = a;
    *role == b.role
        && *semantic_key == b.semantic_key
        && *action_target == b.action_target
        && *name == b.name
        && *title == b.title
        && *name_found == b.name_found
        && *description == b.description
        && *placeholder == b.placeholder
        && *value == b.value
        && *value_length == b.value_length
        && *text_selection == b.text_selection
        && *state == b.state
        && *live == b.live
        && *set_size == b.set_size
        && *pos_in_set == b.pos_in_set
        && *level == b.level
        && *key == b.key
        && *bounds == b.bounds
        && *role_description == b.role_description
        && *item == b.item
        && *action == b.action
        && *press == b.press
        && *carries_out == b.carries_out
        && *icon == b.icon
        && *drawn == b.drawn
        && *block_face == b.block_face
        && *numeric_range == b.numeric_range
}

fn inspection_own_eq(a: &InspectionNode, b: &InspectionNode) -> bool {
    let InspectionNode {
        path,
        widget,
        test_id,
        focusable,
        rect,
        child_clip,
        page_title,
        layout,
        paint_key,
        semantics: _,
        children: _,
    } = a;
    *path == b.path
        && *widget == b.widget
        && *test_id == b.test_id
        && *focusable == b.focusable
        && *rect == b.rect
        && *child_clip == b.child_clip
        && *page_title == b.page_title
        && *layout == b.layout
        && *paint_key == b.paint_key
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::{a11y::AccessState, a11y::Role};

    fn item(key: u64, name: &str) -> AccessNode {
        AccessNode::new(Role::ListItem)
            .with_name(name)
            .with_key(key)
    }

    fn snapshot(items: Vec<AccessNode>, field: &str) -> InspectionSnapshot {
        let list = AccessNode::new(Role::List).with_children(items);
        let input = AccessNode::new(Role::TextInput)
            .with_name("Message")
            .with_value(field)
            .with_state(AccessState::new().focusable(true).focused(true));
        let app = AccessNode::new(Role::Group).with_children(vec![input, list]);
        let node = |path: &str, semantics, children| InspectionNode {
            path: path.into(),
            widget: path.into(),
            test_id: None,
            focusable: false,
            rect: [0.0, 0.0, 100.0, 100.0],
            child_clip: None,
            page_title: None,
            layout: None,
            paint_key: None,
            semantics,
            children,
        };
        InspectionSnapshot {
            viewport: [100, 100],
            keyboard_focus_owner: Some("App[0]".into()),
            root: node("Shell[0]", None, vec![node("App[0]", Some(app), vec![])]),
        }
    }

    fn items(keys: impl IntoIterator<Item = u64>) -> Vec<AccessNode> {
        keys.into_iter()
            .map(|key| item(key, &format!("Message {key}")))
            .collect()
    }

    fn patch(
        old: &InspectionSnapshot,
        new: &mut InspectionSnapshot,
    ) -> (String, InspectionPatchStats) {
        let mut out = Vec::new();
        let stats = write_inspection_patch(old, new, &mut out);
        (String::from_utf8(out).unwrap(), stats)
    }

    tilo_test_env::scenario! {
        /// The patch between two inspection snapshots built in memory: nothing, one field, one row,
        /// or a whole node.
        /// Each phase was a test of its own and builds its own fixture.
        fn an_inspection_patch_sends_only_what_changed;

        phase an_unchanged_tree_patches_nothing;
        {
            let old = snapshot(items(0..50), "hello");
            let mut new = snapshot(items(0..50), "hello");
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(text, "[]");
            assert!(stats.is_empty());
        }

        phase a_keystroke_sends_the_field_alone;
        {
            let old = snapshot(items(0..50), "hello");
            let mut new = snapshot(items(0..50), "hello!");
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(
                stats,
                InspectionPatchStats {
                    changed: 1,
                    added: 0,
                    removed: 0
                }
            );
            assert!(text.starts_with(r#"[{"p":["root",0,"s",0],"own":{"role":"TextInput""#));
            assert!(text.contains(r#""value":"hello!""#));
            assert!(
                text.contains(r#""children":[]"#),
                "own fields go without children"
            );
            assert!(text.len() < 600, "{} bytes: {text}", text.len());
            assert_eq!(
                new.root.children[0]
                    .semantics
                    .as_ref()
                    .unwrap()
                    .children
                    .len(),
                2
            );
        }

        phase a_message_in_the_middle_costs_that_message;
        {
            let old = snapshot(items(0..50), "");
            let mut new = snapshot(items((0..20).chain([99]).chain(20..50)), "");
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(
                stats,
                InspectionPatchStats {
                    changed: 0,
                    added: 1,
                    removed: 0
                }
            );
            assert!(text.contains(r#"{"p":["root",0,"s",1],"splice":[20,0,[{"role":"ListItem""#));
            let mut gone = snapshot(items((0..10).chain(11..50)), "");
            let (text, stats) = patch(&old, &mut gone);
            assert_eq!(stats.removed, 1);
            assert_eq!(stats.added + stats.changed, 0);
            assert_eq!(text, r#"[{"p":["root",0,"s",1],"splice":[10,1,[]]}]"#);
        }

        phase only_the_rows_that_changed_in_a_list_are_carried;
        {
            // Two rows gone from the middle, with thirteen untouched rows
            // after them: a patch that matched from both ends would carry
            // everything between the first change and the last.
            let old = snapshot(items(0..20), "");
            let mut new = snapshot(
                items({
                    let mut keys: Vec<u64> = (0..20).collect();
                    keys.retain(|key| *key != 3 && *key != 7);
                    keys
                }),
                "",
            );
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(
                stats,
                InspectionPatchStats {
                    changed: 0,
                    added: 0,
                    removed: 2
                },
                "{text}"
            );
            assert!(
                text.contains(r#"{"p":["root",0,"s",1],"splice":[3,1,[]]}"#),
                "{text}"
            );
            assert!(
                text.contains(r#"{"p":["root",0,"s",1],"splice":[6,1,[]]}"#),
                "{text}"
            );
            // Rows arriving apart keep their neighbours' identity too.
            let old = snapshot(items(0..20), "");
            let mut arriving: Vec<u64> = (0..20).collect();
            arriving.insert(3, 90);
            arriving.insert(13, 91);
            let mut new = snapshot(items(arriving), "");
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(
                stats,
                InspectionPatchStats {
                    changed: 0,
                    added: 2,
                    removed: 0
                },
                "{text}"
            );
            assert_eq!(text.matches("\"splice\"").count(), 2, "{text}");
        }

        phase semantics_that_appear_go_whole;
        {
            let old = snapshot(items(0..3), "");
            let mut new = snapshot(items(0..3), "");
            new.root.semantics = Some(AccessNode::new(Role::Window).with_name("Shell"));
            let (text, stats) = patch(&old, &mut new);
            assert_eq!(stats.added, 1);
            assert!(text.starts_with(r#"[{"p":["root","s"],"full":{"role":"Window""#));
            let (text, stats) = patch(&new, &mut snapshot(items(0..3), ""));
            assert_eq!(stats.removed, 1);
            assert!(text.contains(r#"{"p":["root","s"],"full":null}"#));
        }
    }
}
