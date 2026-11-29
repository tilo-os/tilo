app so.tilo.example.tree-browser "Tree Browser" (icon: .folder, category: .utility)

// Tree browser: master-detail navigation that adapts to the window.
//
// A `ui.TreeView` in the sidebar of a `ui.NavShell` picks a section of the notebook; the content
// beside it edits that section. A wide window shows both side by side; a narrow one shows one at
// a time, the tree first, and choosing a section brings its page forward with a Back to the tree.
// The shell does that layout itself: the view only says which part is the sidebar and which is
// the content.
//
// Which section is chosen is the window's own state (`state chosen`): never stored, synced or
// undone, and another window of the same notebook chooses its own. What the person writes in a
// section is resource state: the notebook's tree and its sections are made with it (`initial
// action`), empty, and every edit is an undoable change. Only a section holds writing: a group
// is a node of the tree with no section, so there is nothing of a group to write in or share.
/// Where a node stands in the notebook: the fixed places the sections are filed under.
enum Place {
    notebook
    work
    projects
    meetings
    personal
    journal
}

/// A notebook: the nodes of its tree, and the sections that hold what is written. Stored, synced
/// and undoable.
type Notebook {
    nodes: Collection<Node>
    sections: Collection<Section>
}

/// One node of the notebook's tree: a group of other nodes, or the place of a section.
type Node {
    /// Which place of the notebook it is: what the tree calls it.
    place: Place
    /// The node it stands under; none for the notebook itself.
    parent: Option<Node> = .none
    /// Whether it groups other nodes rather than holding a section.
    group: Bool = false
}

/// What is written in one section of the notebook.
type Section {
    /// The node of the tree it stands at.
    node: Node
    /// The section's title, as its writer names it. Text: two people typing at once both keep
    /// what they typed.
    title: Text = ""
    /// What is written in the section.
    notes: Text = ""
    /// Whether the section was shared.
    shared: Bool = false
}

root Notebook

default view window for Notebook

/// A new notebook's tree, and every section there is, empty, under the groups that hold them.
/// The same on every device that makes one.
initial action sections(nb: Notebook) {
    let top = nb.nodes.insert(Node(place: .notebook, group: true))
    let work = nb.nodes.insert(Node(place: .work, parent: top, group: true))
    nb.sections.insert(Section(node: nb.nodes.insert(Node(place: .projects, parent: work))))
    nb.sections.insert(Section(node: nb.nodes.insert(Node(place: .meetings, parent: work))))
    let personal = nb.nodes.insert(Node(place: .personal, parent: top, group: true))
    nb.sections.insert(Section(node: nb.nodes.insert(Node(place: .journal, parent: personal))))
}

/// Shares a section.
action share(s: Section) (icon: .share, label: "Share a section") {
    s.shared = true
}

/// The section at the node `n`; none for a group.
fn section_at(nb: Notebook, n: Node) -> Option<Section> {
    nb.sections.find(s -> s.node == n)
}

/// What the tree calls a node.
fn name_of(n: Node) -> Text {
    match n.place {
        .notebook => "Notebook",
        .work => "Work",
        .projects => "Projects",
        .meetings => "Meetings",
        .personal => "Personal",
        .journal => "Journal",
    }
}

/// How deep a node stands: none under the notebook itself.
fn depth_of(n: Node) -> Int {
    if let p = n.parent { if let q = p.parent { 2 } else { 1 } } else { 0 }
}

/// The notebook's window: the tree of its sections beside the section chosen.
view window(nb: Notebook) {
    // The section the window shows: the first until the person chooses another, kept for this
    // window alone.
    state chosen: Option<Section> = nb.sections.first()
    // How many times a section was chosen: each choice brings the content forward in a narrow
    // window, a second choice of the section already shown too.
    state choices: Int = 0
    ui.NavShell(
        content_kind: .page,
        sidebar_title: "Sections",
        title: if let s = chosen { name_of(s.node) },
        content_key: "{choices}",
    ) {
        sidebar: {
            ui.TreeView(
                name: "Notebook sections",
                fill: true,
                single_click: true,
                selection: if let s = chosen { [s.node] },
            ) {
                // Choosing a section shows it; a group only opens and closes.
                on select(n: Node): set(chosen, section_at(nb, n) ?? chosen)
                    .then(set(choices, choices + 1))
                on activate(n: Node): set(chosen, section_at(nb, n) ?? chosen)
                    .then(set(choices, choices + 1))
                for n in nb.nodes {
                    ui.TreeViewNode(
                        n,
                        name_of(n),
                        parent: n.parent,
                        depth: depth_of(n),
                        branch: n.group,
                        navigates: false,
                    )
                }
            }
        }
        content: {
            if let s = chosen {
                section_page(s)
            }
        }
    }
}

/// One section's page: its name, its title and notes, a preview of them, and Share.
view section_page(s: Section) {
    page {
        ui.Text(name_of(s.node), role: .title) as heading
        ui.TextInput(bind: s.title, placeholder: "Untitled section") as title
        ui.TextInput(bind: s.notes, placeholder: "Write something…", lines: 6) as notes
        ui.Text("Preview", role: .heading)
        // The preview reads the same fields the inputs edit: it follows every keystroke, and
        // every edit by someone else.
        ui.Text(s.title, role: .heading) as title_preview
        ui.Text(s.notes) as notes_preview
        ui.Button("Share", icon: .share) {
            on press: share(s)
        } as share_button
    }
}

/// A notebook someone has been writing in: a weekly meeting and a day's journal.
scenario "a week's notes" {
    let nb = root Notebook
    if let meetings = nb.sections.find(s -> s.node.place == .meetings) {
        meetings.title = "Weekly sync"
        meetings.notes = "Agreed on the release date."
    }
    if let journal = nb.sections.find(s -> s.node.place == .journal) {
        journal.notes = "Walked the dog."
    }
}
