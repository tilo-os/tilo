app so.tilo.notes "Notes" (
    icon: .notebook,
    category: .office,
    tagline: "Notes you write alone or together",
    keywords: ["note", "memo", "memos", "notebook", "journal", "markdown", "notepad", "textedit", "apple notes", "google keep", "onenote", "obsidian", "notiz", "notizbuch", "aufzeichnungen", "zettel", "merkzettel", "tagebuch", "notizen machen"],
    splash_budget: 250,
)

use so.tilo.lang.discussion as discussion
use so.tilo.session as session
use tilo.workspace as workspace

/// A note: a title, a body, the note it stands under, the tags people gave it and the
/// reactions they left on it.
type Note (untitled: "Untitled") {
    title: Text
    body: RichText
    /// The pictures the note shows, by the address of their content: the name each was taken in
    /// as. The body says where a picture is and no more, and an export writes it beside the note
    /// under the name it came in as, which only this says.
    images: Map<Text>
    parent: Option<Note>
    pinned: Bool = false
    /// Whether this note is archived out of the active notebook list.
    archived: Bool = false
    tags: Set<Text>
    /// Who reacted to the note, by emoji: the person and agent each pill in its header stands
    /// for, and whose own reaction a press on it takes back.
    reactions: Map<Set<Actor>>
    /// The reactions it had in the native Notes app, each emoji with how many reacted with it:
    /// who reacted there is not carried, since this app names people only as its own members.
    reacted: Text = ""
    /// The file the note was imported from, by the address of its content: importing the same
    /// file again opens this note rather than making a second one.
    source: Text = ""
    /// The name that file had, path inside its archive included: an import that keeps a
    /// package's nesting finds the note a page stands under by it.
    origin: Text = ""
    /// Who wrote the page where it came from, when another service held it before this
    /// notebook: kept with the note so a page brought over still says whose words it is.
    by: Text = ""
    /// The service that page came from, when it came from one (`Outline`).
    service: Text = ""
    /// Where that page is read there, when it came from one: importing the same page again
    /// opens this note rather than making a second one.
    page: Text = ""
    /// When the page was written there, and last changed there, as that service said it.
    created: Text = ""
    updated: Text = ""
    /// The address of the picture the person last chose to write in, and how many times they
    /// have chosen one: the page hands both to the editor, which writes the picture in where
    /// they are writing rather than at the end of the note.
    chosen: Text = ""
    chosen_count: Int merge counter = 0

    search {
        filter pinned (icon: .pin)
        filter archived (icon: .archive)
        filter tags
    }
}

/// The workspace's notes.
///
/// Its notes, in the tree's order, and the tags those notes carry.
type Notebook (label: "Notes", noun: "notebook") {
    notes: Collection<Note>
    /// The tags the notebook's notes carry, one a name notes hold by: a note keeps its tags as
    /// words, and the notebook keeps the list a person names, renames and deletes them from.
    tags: Collection<Tag>
    /// What the app last did, in a line the person reads and may close: a link copied.
    notice: Text = ""
}

/// A tag of the notebook: a name notes carry, listed once so a person reads, renames and
/// deletes it in one place, and every note that carries it follows.
type Tag {
    name: Text
}

/// One place in a note the words a person looked for stand: the paragraph they are in, counted
/// from the note's first, and its words.
type Found {
    /// The paragraph, counted from the note's first (1).
    at: Int
    /// The paragraph's words.
    words: Text
    /// The address to pass to edit-block on this note.
    block: Text
}

root notebook: Notebook

default view notebook for Notebook

default view note_editor for Note

row view note_row for Note

place view notes for Notebook

/// Starts a note titled `title` and saying `body` (Markdown) when the caller knows them already.
/// Started from the notebook both are empty: what is typed first names it. It stands under
/// `parent` (at the top of the tree when none) and — where a caller names the note it belongs
/// after (`after`) — at that place among the notes there; without one it comes after the notes
/// already under `parent`, never at the foot of a tree it does not stand in.
primary action new_note(
    nb: Notebook,
    title: Text = "",
    body: Text = "",
    parent: Option<Note> = .none,
    after: Option<Note> = .none,
) -> Note (icon: .plus) {
    let made = nb.notes.insert(
        Note(title: title, body: RichText.from_markdown(body), parent: parent),
    )
    let over = after ?? place_under(nb, parent, made)
    if let x = over { nb.notes.move(made, after: x) }
    made
}

/// The note a new note under `parent` comes after: the note given, else the last of the notes
/// under it — the end of the branch it opens, its own notes' notes included, so the note comes
/// after all of them and the tree still reads in the order its notes were made — else `parent`
/// itself, and nothing under a parent with no notes at all.
fn place_under(nb: Notebook, parent: Option<Note>, made: Note) -> Option<Note> {
    if let p = parent {
        if let last = nb.notes.filter(x -> x.parent == parent and x != made).last() {
            .some(nb.notes.descendants(last, .parent).last() ?? last)
        } else { .some(p) }
    } else { .none }
}

/// Starts a note inside `n`'s own, after the notes it already holds, titled `words` when the
/// caller knows them already (a `/page` in one of `n`'s blocks names the page it makes with the
/// words that stood there): the note the window has open too, so a person writing one starts the
/// note it stands under without finding its row. It is `n`'s action, so the window offers it for
/// the note it shows and its row offers it.
action new_child(n: Note, words: Text = "") -> Note (icon: .plus, label: "New sub-note") {
    let made = notebook.notes.insert(Note(title: words, parent: n))
    if let last = notebook.notes.filter(x -> x.parent == n and x != made).last() {
        notebook.notes.move(made, after: notebook.notes.descendants(last, .parent).last() ?? last)
    } else { notebook.notes.move(made, after: n) }
    made
}

/// The window's search narrows the notebook's tree to the notes it finds, and opens the first
/// of them: the note a person searched for is the one they read.
action search_notebook(nb: Notebook, text: Text) {
    if text != "" {
        if let first = nb.notes.matching(text).first() {
            let shown: Option<Note> = .some(first)
            window_state("open_note", shown)
        }
    }
}

/// Pins or unpins a note.
action pin(n: Note, pinned: Bool = not n.pinned) (
    label: if pinned { "Pin" } else { "Unpin" },
    icon: .pin,
    on: n.pinned,
) {
    n.pinned = pinned
}

/// Archives or restores a note out of the active notebook list.
action archive(n: Note, archived: Bool = not n.archived) (
    label: if archived { "Archive" } else { "Restore" },
    icon: .archive,
    on: n.archived,
) {
    n.archived = archived
}

/// Appends a Markdown block snippet (`checklist`, `code`, `quote`, `callout`, `divider`) to `n`.
action insert_block(n: Note, kind: Text) (
    icon: .plus,
    label: "Insert block",
    did: "inserted a block",
) {
    let snippet = if kind == "checklist" {
        "- [ ] New task"
    } else if kind == "code" {
        "```\n\n```"
    } else if kind == "quote" {
        "> Quote"
    } else if kind == "callout" { "> **Note:** Key takeaway" } else { "---" }
    n.body = n.body.appended(RichText.from_markdown(snippet))
}

/// Moves a note to a place in the tree: at the end of `parent`'s own, or where `before` stands.
action move_to(nb: Notebook, moved: Note, parent: Option<Note>, before: Option<Note>) (
    label: "Move to",
    group: "Move",
) {
    require not within(nb.notes, parent, moved) and not within(nb.notes, before?.parent, moved) "A note cannot go inside itself"
    if let b = before {
        nb.notes.place(moved, .parent, before: b)
    } else {
        nb.notes.place(moved, .parent, inside: parent)
    }
}

/// Moves a note to just after `n` and every note under it: the place a drop after a row asks
/// for, which names the row it lands after rather than the row after that one.
action move_after(nb: Notebook, moved: Note, n: Note) (label: "Move after", group: "Move") {
    require not within(nb.notes, n, moved) "A note cannot go inside itself"
    nb.notes.place(moved, .parent, after: n)
}

/// Puts a note under the note it stands over, with the notes under it, as `Tab` does in the
/// tree; with none named, it goes under the note above it.
action indent(n: Note, above: Option<Note> (above)) (
    label: "Indent",
    icon: .arrow_right,
    group: "Move",
) {
    applies above != .none and above != n.parent "Nothing over it to move under"
    notebook.notes.place(n, .parent, under: above)
}

/// Puts a note beside the note it stands in, just after it and the notes under it, as
/// `Shift-Tab` does in the tree.
action outdent(n: Note) (label: "Outdent", icon: .arrow_left, group: "Move") {
    applies n.parent != .none "It is at the top level already"
    if let p = n.parent {
        notebook.notes.place(n, .parent, after: p)
    }
}

/// Puts a note just over the note above it, with the notes under it, as `Alt-Up` does in the
/// tree; with none named, over the note just above it.
action move_up(n: Note, above: Option<Note> (above)) (
    label: "Move up",
    icon: .arrow_up,
    group: "Move",
) {
    applies above != .none "Nothing over it to move it over"
    notebook.notes.place(n, .parent, up: above)
}

/// Puts a note just under the note below it and the notes under that one, with its own notes
/// after it, as `Alt-Down` does in the tree.
action move_down(n: Note) (label: "Move down", icon: .arrow_down, group: "Move") {
    notebook.notes.place(n, .parent, down: .none)
}

/// Copies a note, with every note under it, just after the one it copies.
action duplicate(nb: Notebook, n: Note) -> Note (
    icon: .copy,
    label: "Duplicate",
    key: "Ctrl+Shift+D",
) {
    let under = nb.notes.descendants(n, .parent)
    let copy = nb.notes.insert(copied(n, n.parent))
    for t in n.tags {
        copy.tags.add(t)
    }
    if let last = last_below(nb.notes, n) {
        nb.notes.move(copy, after: last)
    } else { nb.notes.move(copy, after: n) }
    // Each copy hangs under the copy of the note it stands under, at the place it takes itself.
    for x in under {
        let under_copy = under.index_of(x.parent ?? n) ?? -1
        let at = nb.notes.descendants(copy, .parent).at(under_copy) ?? copy
        let below = last_below(nb.notes, at) ?? at
        let made = nb.notes.insert(copied(x, at))
        for t in x.tags {
            made.tags.add(t)
        }
        nb.notes.move(made, after: below)
    }
    copy
}

/// Puts a note's own in the order of their titles, once, for a branch that grew out of order.
action sort_children(nb: Notebook, n: Note) (icon: .a_arrow_down, label: "Sort by title") {
    applies not nb.notes.filter(x -> x.parent == n).is_empty() "It holds no notes"
    let kids = nb.notes.filter(x -> x.parent == n).sort_by(x -> x.title)
    for k in kids {
        let at = kids.index_of(k) ?? 0
        // What it stands after: the note it is of for the first, else the one before it.
        let over = if at == 0 { n } else { kids.at(at - 1) ?? n }
        nb.notes.move(k, after: over)
    }
}

/// Opens the system's keyboard reference: every key the desktop answers, with the chords the
/// person's settings give them. A window of this app answers it on Ctrl+/ (or F1, wherever the
/// desktop keeps that), and the command palette lists it.
action keyboard_shortcuts(nb: Notebook) (
    icon: .command,
    label: "Keyboard shortcuts",
    key: "Ctrl+/",
) {
    session.shortcut(action: "shortcut_help")
}

/// Deletes a note and every note under it, as one change a person takes back at once.
destructive action delete(nb: Notebook, n: Note) (icon: .trash, key: "Delete") {
    for x in nb.notes.descendants(n, .parent) {
        nb.notes.remove(x)
    }
    nb.notes.remove(n)
}

/// Renames a note.
action retitle(n: Note, title: Text) (icon: .pencil, label: "Rename") {
    n.title = title
}

/// Writes `text` (Markdown) at the end of a note, as paragraphs of its own under what it says
/// already: a line, a list or a paragraph added to it, never running on into its last paragraph.
action add_text(n: Note, text: Text) (icon: .pencil, label: "Add text", did: "added to a note") {
    n.body = n.body.appended(RichText.from_markdown(text))
}

/// Writes `text` (Markdown) at the end of the note titled `title`, the case of its letters aside:
/// how an agent or a script that knows a note by its name ("add this to Meeting notes") writes
/// into it without first looking up which note that is.
action append_to_note(nb: Notebook, title: Text, text: Text) (
    icon: .pencil,
    label: "Add to a note",
    did: "added to a note",
) {
    require title.trim() != "" "Choose a note by title"
    require titled(nb, title) != .none "No note is titled {title}"
    require nb.notes.count(n -> n.title.trim().lower() == title.trim().lower()) == 1 "Several notes are titled {title}. Choose a specific note."
    if let n = titled(nb, title) { add_text(n, text) }
}

/// The note titled `title`, the case of its letters and the spaces around it aside.
fn titled(nb: Notebook, title: Text) -> Option<Note> {
    nb.notes.find(n -> n.title.trim().lower() == title.trim().lower())
}

/// Files a note titled `title` and tagged `tag` in one step: what another app writes down of
/// what it did (Today's morning) without waiting on the note it made to name it.
action file_note(nb: Notebook, title: Text, tag: Text) -> Note (
    icon: .file_plus,
    label: "File a note",
) {
    let made = nb.notes.insert(Note(title: title))
    let known = nb.tags.find(t -> t.name.lower() == tag.trim().lower())
    let listed = known?.name ?? tag.trim()
    if known == .none { nb.tags.insert(Tag(name: listed)) }
    made.tags.add(listed)
    made
}

/// Makes a tag of the notebook named `name`, or gives the one already named that: the name is
/// what people, agents and scripts know a tag by.
action new_tag(nb: Notebook, name: Text = "") -> Tag (icon: .tag, label: "New tag") {
    require name.trim() != "" "A tag needs a name"
    nb.tags.find(t -> t.name == name.trim()) ?? nb.tags.insert(Tag(name: name.trim()))
}

/// Gives a note the tag `tag`, and lists the tag in the notebook when it lists none of that
/// name yet: a name is how a person, an agent and a script know a tag.
action tag(n: Note, tag: Text) (icon: .tag, group: "Tags") {
    require tag.trim() != "" "A tag needs a name"
    let nb = root Notebook
    let known = nb.tags.find(t -> t.name.lower() == tag.trim().lower())
    let listed = known?.name ?? tag.trim()
    if known == .none { new_tag(nb, listed) }
    n.tags.add(listed)
}

/// Takes the tag `tag` off a note. The notebook keeps listing it, so a person finds it again
/// for another note; deleting it from the notebook takes it off every note.
action untag(n: Note, tag: Text) (label: "Untag", group: "Tags") {
    require tag.trim() != "" "A tag needs a name"
    // A chip names its own exact spelling. For a different spelling, the one
    // name on this note must agree with the one listed in the notebook.
    require n.tags.contains(tag.trim())
        or not n.tags.any(x -> x.lower() == tag.trim().lower())
        or n.tags.count(x -> x.lower() == tag.trim().lower()) == 1
            and n.tags.filter(x -> x.lower() == tag.trim().lower())
                == (root Notebook).tags
                    .filter(t -> t.name.lower() == tag.trim().lower())
                    .map(t -> t.name) "Use the exact tag name"
    let name = tag.trim()
    if n.tags.contains(name) {
        n.tags.remove(name)
    } else if let carried = n.tags.find(x -> x.lower() == name.lower()) { n.tags.remove(carried) }
}

/// Names a tag of the notebook: every note that carries the old name carries the new one.
action rename_tag(nb: Notebook, tag: Tag, wanted: Text) (icon: .pencil, label: "Rename") {
    require wanted.trim() != "" "A tag needs a name"
    require not nb.tags.any(t -> t.name == wanted.trim() and t.id != tag.id) "The notebook has that tag"
    let before = tag.name
    for n in nb.notes {
        if n.tags.any(t -> t == before) {
            n.tags.remove(before)
            n.tags.add(wanted.trim())
        }
    }
    tag.name = wanted.trim()
}

/// Deletes a tag of the notebook: no note carries the name any more, and the notebook stops
/// listing it.
destructive action delete_tag(nb: Notebook, tag: Tag) (icon: .trash, label: "Delete") {
    for n in nb.notes {
        if n.tags.any(t -> t == tag.name) { n.tags.remove(tag.name) }
    }
    nb.tags.remove(tag)
}

/// Lists the tags the notebook's notes carry, once each: what a notebook written before the
/// notebook listed its tags needs, and what a start that wrote tags straight onto notes left.
migration action carry_word_tags(nb: Notebook) {
    for n in nb.notes {
        for name in n.tags {
            if nb.tags.find(t -> t.name == name) == .none { nb.tags.insert(Tag(name: name)) }
        }
    }
}

/// Finds the words `text` in one note, the case of their letters aside, and answers each
/// matching line with its one-based display number (at) and words. To edit a plain paragraph,
/// pass block unchanged to edit-block with words as before. Block positions start at zero.
/// Search again if the note changes. For nested or multiline blocks use block search.
action find_text(n: Note, text: Text) -> List<Found> (icon: .search, label: "Find in note") {
    applies text.trim() != "" "Type something to find"
    let wanted = text.trim().lower()
    let found: List<Found> = []
    let at = 0
    for line in n.body.text.split("\n") {
        at = at + 1
        if line.lower().contains(wanted) {
            let block = "tl:so.tilo.notes:{n.id}#body.{at - 1}"
            found = [found, [Found(at: at, words: line.trim(), block: block)]].flat_map(x -> x)
        }
    }
    found
}

/// Adds your reaction with an emoji to a note, or takes it back when you had reacted with it: a
/// press on one of its pills, or the pick of the one its add button opened.
action react(n: Note, emoji: Text) (icon: .smile_plus, label: "React") {
    let mine = if let who = n.reactions.get(emoji) { who.any(p -> p == invoker) } else { false }
    if mine { n.reactions.remove(emoji, invoker) } else { n.reactions.add(emoji, invoker) }
}

/// Puts a picture in a note, where its words end, described by `alt` for a reader who cannot see
/// it: the person picks the file, and the note keeps the address of its content rather than the
/// picture, and the name it came in as. Nothing in `alt` can end the Markdown a picture is
/// written with, so a description holding brackets or parentheses still reads as one picture.
action insert_image(n: Note, image: File, alt: Text = "") (icon: .image, did: "added an image") {
    let description = alt
        .trim()
        .replace("[", " ")
        .replace("]", " ")
        .replace("(", " ")
        .replace(")", " ")
    n.body = n.body.appended(RichText.from_markdown("![{description}]({image.url})"))
    n.images.put(image.url, base_name(image.name))
}

/// Writes a picture in where the person is writing: the picture the person chose is handed to
/// the editor, which puts it at the caret, as its own `/image` command does. The note keeps the
/// address of its bytes and the name it came in as, which an export writes beside the note.
action place_image(n: Note, image: File) (icon: .image, did: "added an image") {
    n.chosen = image.url
    n.chosen_count += 1
    n.images.put(image.url, base_name(image.name))
}

/// Keeps a picture the editor wrote into a note where the person pasted or dropped it: the note
/// holds the address of its bytes, and the name it came in as, which an export writes beside it.
/// `picture` is the editor's word of it: its name, then the address of its content. A picture
/// already named by the note — one the person chose with `place_image` — keeps that name.
action keep_image(n: Note, picture: List<Text>) (did: "added an image") {
    let address = picture.at(1) ?? ""
    if address != "" and n.images.get(address) == .none {
        n.images.put(address, base_name(picture.at(0) ?? "Pasted image.png"))
    }
}

/// Copies a note's link, as the `[[note]]` another note writes: the person pastes it where a
/// link to this note belongs. A device whose clipboard took no copy says so, rather than reading
/// as copied.
action copy_link(n: Note) uses clipboard (icon: .link, label: "Copy note link") {
    let nb = root Notebook
    if clipboard.copy("[[{n.title}]]") {
        nb.notice = "Copied link to {n.title}"
    } else {
        nb.notice = std.say("Link not copied: the clipboard isn't available")
    }
}

/// Closes the notice the app last said.
action dismiss_notice(nb: Notebook) (icon: .x, label: "Dismiss") {
    nb.notice = ""
}

/// Returns Markdown with links to other notes as plain text. Picture paths such as
/// `<note>/images/<name>` refer to files included when you export the note as a file.
action export_markdown(n: Note) -> Text (icon: .download) {
    note_markdown(n, file_name(n), "", Map<Text>())
}

/// Note links become plain text here, so use the notebook ZIP to keep links between exported
/// notes. A single note saves as a Markdown file. If it has pictures, you get a ZIP with the
/// Markdown file and the pictures. Other linked files are not included.
action export_note(n: Note) -> File (icon: .download, export: "Markdown, 1 note") {
    if n.images.keys().is_empty() {
        File.of_text("{file_name(n)}.md", export_markdown(n))
    } else {
        File.zip("{file_name(n)}.zip", note_files(n, file_name(n), "", Map<Text>()))
    }
}

/// The notebook as a zip, one Markdown file for each note: a note's own under the folder of the
/// note it stands in, and the pictures it shows in its own `images` folder beside it. That is the
/// shape the import reads, so the notebook comes back as the tree it is, titles, bodies and
/// pictures alike.
action export_notebook(nb: Notebook) -> File (icon: .download, export: "Zip of Markdown files") {
    // Every note is named before any file is written: two notes of one title are two files, a
    // note's folder follows the name its note took, and a link reaches the file of the note it
    // names rather than the first note of that title.
    let pages: Map<Text> = Map<Text>()
    let at: Map<Text> = Map<Text>()
    pages_under(nb, .none, "", pages, at)
    File.zip("Notes.zip", files_under(nb, .none, "", pages))
}

/// The notebook as one Markdown document, where each note is a heading one level deeper than
/// the note it stands under (six at the deepest), its body beneath it and the notes under it
/// after it, read as one text in the order the tree keeps it.
action export_notebook_markdown(nb: Notebook) -> File (
    icon: .download,
    export: "One Markdown document",
) {
    File.of_text("Notes.md", notebook_markdown(nb))
}

/// Every note of the notebook as one Markdown document, in the order the tree keeps them.
fn notebook_markdown(nb: Notebook) -> Text {
    markdown_under(nb, .none, 1).join("\n")
}

/// The sections of the notes under `parent` and of the notes under them, `depth` deep: each
/// note's own section, then the sections of the notes it holds, one level deeper.
fn markdown_under(nb: Notebook, parent: Option<Note>, depth: Int) -> List<Text> {
    let sections: List<Text> = []
    for kid in kids_of(nb, parent) {
        sections = [
            sections,
            [markdown_of_note(kid, depth)],
            markdown_under(nb, .some(kid), depth + 1),
        ]
            .flat_map(x -> x)
    }
    sections
}

/// One note as its section of the notebook's document: its title a heading `depth` deep — Markdown
/// has six, so a deeper note stands at the sixth — and its body under it when it says anything.
fn markdown_of_note(n: Note, depth: Int) -> Text {
    let hashes = ["#", "##", "###", "####", "#####", "######"].at(depth.min(6) - 1) ?? "#"
    let body = n.body.markdown.trim()
    let title = n.title.trim()
    if body == "" { "{hashes} {title}\n" } else { "{hashes} {title}\n\n{body}\n" }
}

/// Names the notes under `parent`, and the notes under them, in the order the notebook keeps
/// them: `pages` takes the address each note is written at, by the note's id, and `at` the note
/// each address is written for, which is what a link asks for.
fn pages_under(
    nb: Notebook,
    parent: Option<Note>,
    folder: Text,
    pages: Map<Text>,
    at: Map<Text>,
) -> Map<Text> {
    for kid in kids_of(nb, parent) {
        let name = free_name(folder, file_name(kid), at)
        pages.put(kid.id, "{folder}{name}.md")
        at.put("{folder}{name}.md", kid.id)
        pages_under(nb, .some(kid), "{folder}{name}/", pages, at)
    }
    pages
}

/// The notes that stand under `parent`, in the order the notebook keeps them: asked of the
/// store's index of the parent each note names, never by walking the notes beside it.
fn kids_of(nb: Notebook, parent: Option<Note>) -> List<Note> {
    if let p = parent {
        nb.notes.descendants(p, .parent).filter(x -> x.parent == parent)
    } else { nb.notes.filter(x -> x.parent == parent) }
}

/// The name a note whose title gives `base` is written under in `folder`: `base` itself, and —
/// where a note of the folder took it already — the first of `base (2)`, `base (3)`, … that none
/// of them took. Two `Ideas` under one note are `Ideas.md` and `Ideas (2).md`, and a note titled
/// `Ideas (2)` beside them keeps a file of its own too: no note's file stands over another's.
fn free_name(folder: Text, base: Text, at: Map<Text>) -> Text {
    free_from(folder, base, 1, at)
}

/// The first of the names a note whose title gives `base` may take, from the `place`th one on.
fn free_from(folder: Text, base: Text, place: Int, at: Map<Text>) -> Text {
    let name = if place == 1 { base } else { "{base} ({place})" }
    if at.get("{folder}{name}.md") == .none { name } else { free_from(folder, base, place + 1, at) }
}

/// The files of the notes under `parent`, each at `folder`: a note's own, then — at the folder
/// its own name adds — the files of the notes under it. The tree is walked once from the notes
/// that stand at the top, so a notebook of ten thousand notes costs its notes, and not a walk of
/// the whole notebook for each of them.
fn files_under(nb: Notebook, parent: Option<Note>, folder: Text, pages: Map<Text>) -> List<File> {
    kids_of(nb, parent).flat_map(kid -> files_of(nb, pages, folder, kid))
}

/// The files one note of the notebook's export holds at `folder`: its own Markdown and pictures,
/// then the notes under it, at the folder the name it is written under adds.
fn files_of(nb: Notebook, pages: Map<Text>, folder: Text, n: Note) -> List<File> {
    let name = stem_of(base_name(page_path(n, pages)))
    [note_files(n, name, folder, pages), files_under(nb, .some(n), "{folder}{name}/", pages)]
        .flat_map(files -> files)
}

/// The address an export writes `n` at: the one the notebook's export gave it, and the one its
/// title gives it where it is written alone (`export_note`, `export_markdown`).
fn page_path(n: Note, pages: Map<Text>) -> Text {
    pages.get(n.id) ?? "{file_name(n)}.md"
}

/// Imports a Markdown file as a note, or opens the note that file already made: a note keeps the
/// address of the file it came from, so importing the same file twice makes one note. The note
/// stands under the note of the folder its file's path names — `Q3 plan/Ideas.md` under
/// `Q3 plan.md` — and at the top of the tree when its path names no folder. Its title is the
/// document's first heading, or the file's name; the heading it says the title with is not said
/// again in its body.
action import_markdown(nb: Notebook, file: File) -> Note (
    icon: .file_plus,
    did: "imported a note",
    opens: ["text/markdown", "text/plain", .md, .markdown, .txt],
) {
    // A Markdown or plain-text file opens in the notebook with this: Files and the person's own
    // file system hand the file over as the file it is. A file larger than a mebibyte is no
    // note: it would tell the store to hold what no person writes in one, so it says so instead.
    // Its words are read before its size is measured: a file whose content this device does not
    // hold has no size to ask, and the note still says why it was no words.
    let too_big = match file.text() {
        .ok(text) => text.len() > 1048576,
        .err => false,
    }
    if too_big {
        if let held = nb.notes.find(n -> n.source == file.url) {
            return held
        }
        return nb.notes.insert(
            failed_note(file, "The Markdown is larger than {std.size(1048576, .mib)}"),
        )
    }
    import_page(nb, file, "", "", "", "", "")
}

/// Imports a page another service held as a note, keeping whose words it is and where it stood
/// there: what `tilo migrate` calls for each page it brings over, and what a person's own import
/// of a file does without a service's words. A page imported by its address there again opens the
/// note it made, whatever the page says now; the note stands under the note of the folder its
/// file's path names.
action import_page(
    nb: Notebook,
    file: File,
    by: Text,
    service: Text,
    page: Text,
    created: Text = "",
    updated: Text = "",
) -> Note (icon: .file_plus, label: "Import a page from a service", did: "imported a note") {
    if let imported = nb.notes.find(n -> n.source == file.url or page != "" and n.page == page) {
        return imported
    }
    let named = page_name(file.name)
    let fresh = match file.text() {
        .ok(text) => {
            let title = first_heading(text) ?? named
            Note(
                title: title,
                body: RichText.from_markdown(without_heading(text, title)),
                source: file.url,
                origin: file.name,
                by: by,
                service: service,
                page: page,
                created: created,
                updated: updated,
            )
        }
        // A file that is not text still makes a note, saying what became of it: the person sees
        // the file they chose, and why it is not a note's words.
        .err(why) => {
            Note(
                title: named,
                body: RichText(why),
                source: file.url,
                origin: file.name,
                by: by,
                service: service,
                page: page,
                created: created,
                updated: updated,
            )
        }
    }
    let made = nb.notes.insert(fresh)
    if let parent = nb.notes.find(n -> n.origin == "{folder_of(file.name)}.md") {
        made.parent = parent
        if let last = nb.notes.filter(x -> x.parent == parent and x != made).last() {
            nb.notes.move(made, after: last)
        } else { nb.notes.move(made, after: parent) }
    }
    made
}

/// Imports a note given as words rather than a file: its title, its body as Markdown, the
/// pictures it shows and the notes its links lead to. A caller holding a page as text — a
/// script, an agent, a migration — makes the note without writing a file first: `pictures` are
/// the files the body names as `![alt](name)`, each by the name it came in as, which the note
/// keeps so an export writes it beside the note again; `links` names, by the path a link leads
/// to, the note it opens. The note stands at the top of the tree.
action import_text(
    nb: Notebook,
    title: Text,
    markdown: Text,
    pictures: Option<List<File>> = .none,
    links: Option<Map<Text>> = .none,
) -> Note (icon: .file_plus, label: "Import a note as text", did: "imported a note") {
    // A heading that says the title is the title, not a line of the body said twice.
    let shown = without_heading(markdown, title)
    if let files = pictures {
        for picture in files {
            let named = base_name(picture.name)
            if shown.contains("]({named})") {
                shown = shown.replace("]({named})", "]({picture.url})")
            }
        }
    }
    let leads_to = match links {
        .some(pages) => pages,
        .none => Map<Text>(),
    }
    let made = nb.notes.insert(
        Note(title: title, body: RichText.from_markdown(shown, links: leads_to, from: "")),
    )
    if let files = pictures {
        for picture in files {
            if shown.contains(picture.url) {
                made.images.put(picture.url, base_name(picture.name))
            }
        }
    }
    made
}

/// Imports a notebook another tool wrote: a zip of pages, or the JSON a Notion API page listing
/// answers. A zip comes in under the notebook, a page under the page that held it, in one change:
/// undo takes the whole import back. That is this app's own notebook written out, a Notion export,
/// and what `tilo migrate` brings from a wiki: a page per `.md` file, its pictures beside it, and a
/// database beside it as a `.csv` that becomes a table at its page. Each page's title is its first
/// heading, or its file's name; the pictures a page shows are the files it stands beside, a
/// reference read from the page's own folder, and a link to a page of the archive is the reference
/// to the note that page made. A migration says where each page came from in its own file beside
/// the pages, and a page that is imported already keeps the note it made. A listing carries no
/// files, so each of its pages is a note at the top of the tree.
action import_archive(nb: Notebook, file: File) (
    icon: .file_plus,
    did: "imported a notebook",
    opens: ["application/zip", "application/json", .zip, .json],
) {
    // A listing carries no files, so each of its pages is one note at the top of the tree.
    if file.media == "application/json" {
        let text = match file.text() {
            .ok(text) => text,
            .err(why) => {
                if nb.notes.find(n -> n.source == file.url) == .none {
                    nb.notes.insert(failed_note(file, why))
                }
                return
            }
        }
        let value = match json.parse(text) {
            .ok(value) => value,
            .err(why) => {
                if nb.notes.find(n -> n.source == file.url) == .none {
                    nb.notes.insert(failed_note(file, why))
                }
                return
            }
        }
        let made = 0
        for page in listing_pages(value) {
            let title = page.at(0) ?? ""
            let markdown = page.at(1) ?? ""
            // A page whose note is here already keeps it: the same listing twice is one page.
            if nb.notes.find(n -> n.source == file.url and n.title == title) == .none {
                nb.notes.insert(
                    Note(
                        title: title,
                        body: RichText.from_markdown(markdown),
                        source: file.url,
                        origin: file.name,
                    ),
                )
                made = made + 1
            }
        }
        if made == 0 and nb.notes.find(n -> n.source == file.url) == .none {
            nb.notes.insert(failed_note(file, "This page listing holds no page."))
        }
        return
    }
    // An archive of pages opens in the notebook with this, as one holding a notebook does.
    match file.files() {
        .ok(files) => {
            let names = files.map(f -> f.name)
            let pictures = files.filter(f -> f.media.starts_with("image/"))
            // Where each page of a migration came from, by the file it is written at: a page of
            // an export nobody migrated is at no key of it.
            let came_from = provenance(files)
            // A page under the page it stood under comes after it: its parent is a note then.
            let pages = files
                .filter(f -> f.media == "text/markdown")
                .filter(p -> not p.name.starts_with("__MACOSX/"))
                .sort_by(p -> p.name.split("/").len())
            // An archive of more pages than a person brings over in one go is refused whole,
            // with its own sentence, as the importer that came before this app did.
            if pages.len() > 256 {
                if nb.notes.find(n -> n.source == file.url) == .none {
                    nb.notes.insert(failed_note(file, "The export holds more than 256 pages"))
                }
                return
            }
            let fresh = pages.filter(p -> note_of(nb, p, came_from) == .none)
            // Every page makes its note before any page is read: a link reaches the note a page
            // written after it made, whichever of the two stands first in the archive.
            let at: Map<Text> = Map<Text>()
            for page in pages {
                if let existing = note_of(nb, page, came_from) {
                    at.put(page.name, existing.id)
                } else {
                    let record = came_from.get(page.name) ?? ""
                    let named = record_field(record, 1)
                    let title = if named != "" { named } else { page_name(page.name) }
                    let parent = under_note(nb, page, record)
                    let made = nb.notes.insert(
                        Note(
                            title: title,
                            body: RichText(""),
                            parent: parent,
                            source: page.url,
                            origin: page.name,
                            by: record_field(record, 2),
                            service: record_field(record, 3),
                            page: record_field(record, 4),
                            created: record_field(record, 6),
                            updated: record_field(record, 7),
                        ),
                    )
                    at.put(page.name, made.id)
                    if let p = parent {
                        if let last = nb.notes.filter(x -> x.parent == p and x != made).last() {
                            nb.notes.move(made, after: last)
                        } else { nb.notes.move(made, after: p) }
                    }
                }
            }
            // Then what each page says, the tables its export wrote beside it, and the pictures it
            // shows: the files it stands beside, by the name each stood under, which an export of
            // it writes beside it again.
            for page in fresh {
                let record = came_from.get(page.name) ?? ""
                if let made = note_of(nb, page, came_from) {
                    match page.text() {
                        .ok(text) => {
                            // A service's page keeps the title that service gave it; one of an
                            // export is titled as its first heading says.
                            let named = record_field(record, 1)
                            let title = if named != "" {
                                named
                            } else {
                                first_heading(text) ?? page_name(page.name)
                            }
                            let shown = pictures_shown(
                                without_heading(text, title),
                                page.name,
                                pictures,
                            )
                            made.title = title
                            made.body = RichText.from_markdown(
                                shown,
                                links: at,
                                from: folder_at(page.name),
                            )
                        }
                        .err(why) => {
                            made.body = RichText(why)
                        }
                    }
                    // A database exported beside its page comes after what the page says, as the
                    // table its rows are.
                    for database in csv_beside(page.name, names) {
                        if let data = files.find(f -> f.name == database) {
                            let csv = match data.text() {
                                .ok(text) => text,
                                .err(_) => "",
                            }
                            if let table = csv_table(csv) {
                                made.body = made.body.appended(RichText.from_markdown(table))
                            }
                        }
                    }
                    let shown = made.body.markdown
                    for picture in pictures {
                        if shown.contains(picture.url) {
                            made.images.put(picture.url, base_name(picture.name))
                        }
                    }
                }
            }
        }
        // An archive that does not read says why, in the note it would have filled.
        .err(why) => {
            if nb.notes.find(n -> n.source == file.url) == .none {
                nb.notes.insert(failed_note(file, why))
            }
        }
    }
}

/// The note a file that did not read leaves behind: the file the person chose, and what became of
/// it, rather than a notebook that changed by nothing.
fn failed_note(file: File, why: Text) -> Note {
    Note(title: stem_of(file.name), body: RichText(why), source: file.url, origin: file.name)
}

/// The pages a Notion API page listing describes — the JSON a page's `children` endpoint answers —
/// each as its title then its Markdown: one page per listing, titled by its `title` property, else
/// its first heading, and saying its blocks — headings, paragraphs, lists, checklists, quotes,
/// callouts, code, dividers and the pages inside it — each run with the marks it carries. A
/// listing carries no bytes, so a picture it shows stays the link it was.
fn listing_pages(value: json.Value) -> List<List<Text>> {
    let pages: List<List<Text>> = []
    // A listing is one page's blocks; an array of listings is several pages.
    let listings = as_array(value) ?? [value]
    for listing in listings {
        let blocks = listing_blocks(listing)
        if not blocks.is_empty() {
            let markdown = ""
            for block in blocks {
                markdown = "{markdown}{block_markdown(block)}"
            }
            pages = [pages, [[listing_title(listing, blocks), markdown]]].flat_map(x -> x)
        }
    }
    pages
}

/// The blocks a listing holds: its `results`, one page's blocks in the order they stood, or —
/// when it says none — the listing itself as the one page's blocks.
fn listing_blocks(listing: json.Value) -> List<json.Value> {
    match object_field(listing, "results") {
        .some(held) => as_array(held) ?? [held],
        .none => [listing],
    }
}

/// What a listing's page is called: the `title` it carries, else the `title` property among its
/// properties, else the words of its first heading.
fn listing_title(listing: json.Value, blocks: List<json.Value>) -> Text {
    let named = title_words(listing) ?? ""
    // A page's title stands in its properties, under the one the listing calls `title`.
    if named == "" {
        match object_field(listing, "properties") {
            .some(properties) => {
                if let fields = as_object(properties) {
                    for key in fields.keys() {
                        if let property = fields.get(key) {
                            if text_field(property, "type") == "title" {
                                let words = title_words(property) ?? ""
                                if named == "" {
                                    named = words
                                }
                            }
                        }
                    }
                }
            }
            .none => {}
        }
    }
    if named == "" {
        for block in blocks {
            if block_kind(block) == "heading_1" {
                if let body = object_field(block, "heading_1") {
                    if named == "" {
                        named = rich_words(body) ?? ""
                    }
                }
            }
        }
    }
    named.trim()
}

/// One listing block as Markdown: its words in the shape of its kind, then its children — a list
/// item's under it, indented, so they stay its own.
fn block_markdown(block: json.Value) -> Text {
    let kind = block_kind(block)
    let words = block_words(block) ?? ""
    let out = block_line(block, kind, words)
    let indented = kind == "bulleted_list_item" or kind == "numbered_list_item" or kind == "to_do"
    let children = array_field(block, "children")
    for child in children {
        let under = block_markdown(child)
        for line in under.split("\n") {
            if line != "" {
                if indented {
                    out = "{out}    {line}\n"
                } else {
                    out = "{out}{line}\n"
                }
            }
        }
    }
    if indented and not children.is_empty() {
        out = "{out}\n"
    }
    out
}

/// One block's line of Markdown, in the shape of its kind; a kind this notebook has no block for
/// keeps its words as a paragraph rather than dropping them.
fn block_line(block: json.Value, kind: Text, text: Text) -> Text {
    if kind == "heading_1" {
        return "# {text}\n\n"
    }
    if kind == "heading_2" {
        return "## {text}\n\n"
    }
    if kind == "heading_3" {
        return "### {text}\n\n"
    }
    if kind == "bulleted_list_item" {
        return "- {one_line(text)}\n"
    }
    if kind == "numbered_list_item" {
        return "1. {one_line(text)}\n"
    }
    if kind == "to_do" {
        if flag_field(block, "to_do", "checked") {
            return "- [x] {one_line(text)}\n"
        }
        return "- [ ] {one_line(text)}\n"
    }
    if kind == "quote" or kind == "callout" {
        // This notebook has no callout block of its own: a quote carries the same words.
        return "> {one_line(text)}\n\n"
    }
    if kind == "code" {
        let language = match object_field(block, "code") {
            .some(body) => text_field(body, "language"),
            .none => "",
        }
        if language == "" {
            return "```\n{text}\n```\n\n"
        }
        return "```{language}\n{text}\n```\n\n"
    }
    if kind == "divider" {
        return "---\n\n"
    }
    if kind == "child_page" {
        return "[[{one_line(text)}]]\n\n"
    }
    if text.trim() == "" {
        return "\n"
    }
    "{text}\n\n"
}

/// A block's kind: its `type`, else the name of the one object it carries besides what every
/// block has.
fn block_kind(block: json.Value) -> Text {
    let written = text_field(block, "type")
    if written != "" {
        return written
    }
    let found = ""
    if let fields = as_object(block) {
        let listing = [
            "object",
            "id",
            "created_time",
            "last_edited_time",
            "has_children",
            "archived",
        ]
        for key in fields.keys() {
            if not listing.contains(key) {
                if let value = fields.get(key) {
                    if is_object(value) and found == "" {
                        found = key
                    }
                }
            }
        }
    }
    found
}

/// A block's words as Markdown: the runs of its body, each with the marks it carries, or the
/// title a child page is called by.
fn block_words(block: json.Value) -> Option<Text> {
    let kind = block_kind(block)
    if kind == "" {
        return rich_words(block)
    }
    match object_field(block, kind) {
        .some(body) => match rich_words(body) {
            .some(words) => .some(words),
            .none => title_words(body),
        },
        .none => .none,
    }
}

/// A rich text array as Markdown, each run spelled with the marks it carries: code, bold,
/// italic, strikethrough, underline, and the link it opens.
fn rich_words(body: json.Value) -> Option<Text> {
    match object_field(body, "rich_text") {
        .some(held) => match as_array(held) {
            .some(entries) => .some(rich_text_of(entries)),
            .none => .none,
        },
        .none => .none,
    }
}

/// The runs of a rich text array as one text, each spelled with the marks it carries.
fn rich_text_of(entries: List<json.Value>) -> Text {
    let out = ""
    for entry in entries {
        let text = text_field(entry, "plain_text")
        if text == "" {
            text = run_content(entry)
        }
        if text != "" {
            let shown = text
            if flag_field(entry, "annotations", "code") {
                shown = "`{shown}`"
            }
            if flag_field(entry, "annotations", "bold") {
                shown = "**{shown}**"
            }
            if flag_field(entry, "annotations", "italic") {
                shown = "*{shown}*"
            }
            if flag_field(entry, "annotations", "strikethrough") {
                shown = "~~{shown}~~"
            }
            if flag_field(entry, "annotations", "underline") {
                shown = "__{shown}__"
            }
            let href = text_field(entry, "href")
            if href != "" {
                shown = "[{shown}]({href})"
            }
            out = "{out}{shown}"
        }
    }
    out
}

/// The words a title holds: a plain string, the runs of a rich text array, or what a title object
/// carries under `title` or `rich_text`.
fn title_words(body: json.Value) -> Option<Text> {
    match as_text(body) {
        .some(text) => .some(text),
        .none => match as_array(body) {
            .some(entries) => .some(rich_text_of(entries)),
            .none => match object_field(body, "title") {
                .some(title) => title_words(title),
                .none => rich_words(body),
            },
        },
    }
}

/// The content of one rich text run's `text` object.
fn run_content(entry: json.Value) -> Text {
    match object_field(entry, "text") {
        .some(held) => text_field(held, "content"),
        .none => "",
    }
}

/// The value at `key` of a JSON object, when it is one and holds the key.
fn object_field(value: json.Value, key: Text) -> Option<json.Value> {
    match as_object(value) {
        .some(fields) => fields.get(key),
        .none => .none,
    }
}

/// The value as a JSON object's fields, when it is an object.
fn as_object(value: json.Value) -> Option<Map<json.Value>> {
    match value {
        .object(fields) => .some(fields),
        .array(items) => .none,
        .string(text) => .none,
        .number(number) => .none,
        .bool(flag) => .none,
        .null => .none,
    }
}

/// The value as a JSON array's items, when it is an array.
fn as_array(value: json.Value) -> Option<List<json.Value>> {
    match value {
        .object(fields) => .none,
        .array(items) => .some(items),
        .string(text) => .none,
        .number(number) => .none,
        .bool(flag) => .none,
        .null => .none,
    }
}

/// The value as text, when it is a JSON string.
fn as_text(value: json.Value) -> Option<Text> {
    match value {
        .object(fields) => .none,
        .array(items) => .none,
        .string(text) => .some(text),
        .number(number) => .none,
        .bool(flag) => .none,
        .null => .none,
    }
}

/// The value as a flag, when it is a JSON boolean.
fn as_bool(value: json.Value) -> Option<Bool> {
    match value {
        .object(fields) => .none,
        .array(items) => .none,
        .string(text) => .none,
        .number(number) => .none,
        .bool(flag) => .some(flag),
        .null => .none,
    }
}

/// Whether the value is a JSON object.
fn is_object(value: json.Value) -> Bool {
    match as_object(value) {
        .some(fields) => true,
        .none => false,
    }
}

/// The array at `key` of a JSON object, and nothing when it holds none there.
fn array_field(value: json.Value, key: Text) -> List<json.Value> {
    match object_field(value, key) {
        .some(held) => as_array(held) ?? [],
        .none => [],
    }
}

/// The text at `key` of a JSON object, and nothing when it holds none there.
fn text_field(value: json.Value, key: Text) -> Text {
    match object_field(value, key) {
        .some(held) => as_text(held) ?? "",
        .none => "",
    }
}

/// Whether `field` of `key`'s object is true.
fn flag_field(value: json.Value, key: Text, field: Text) -> Bool {
    match object_field(value, key) {
        .some(held) => match object_field(held, field) {
            .some(flag) => as_bool(flag) ?? false,
            .none => false,
        },
        .none => false,
    }
}

/// `text` on one line: a list item's words do not break its marker.
fn one_line(text: Text) -> Text {
    text.replace("\r", " ").replace("\n", " ").trim()
}

/// The file an import from another service carries beside its pages, saying where each came
/// from: one record a line, the first naming the format that line is written in.
fn provenance_file() -> Text {
    "tilo-import.tsv"
}

/// Where each page of `files` came from, by the path of the file it is written at: the record the
/// migration's own file carries for it — the page's title there, who wrote it, the service, its
/// address there, the page it stood under, and when it was written and changed there — each
/// field escaped, so a title holding a tab is still one field. Nothing for a file no migration
/// wrote, and nothing for a file that names another format than this one.
fn provenance(files: List<File>) -> Map<Text> {
    let records: Map<Text> = Map<Text>()
    for f in files {
        if f.name == provenance_file() {
            match f.text() {
                .ok(text) => {
                    let lines = text.split("\n")
                    if let first = lines.first() {
                        if first.trim() == "tilo-import 1" {
                            for line in lines {
                                let fields = line.split("\t")
                                if fields.len() >= 8 {
                                    records.put(unescaped(fields.first() ?? ""), line)
                                }
                            }
                        }
                    }
                }
                .err(_) => {}
            }
        }
    }
    records
}

/// The `at`th field of a provenance record `line`, as the migration wrote it; nothing when the
/// record states no such field.
fn record_field(line: Text, at: Int) -> Text {
    let fields = line.split("\t")
    if line == "" or at >= fields.len() {
        return ""
    }
    unescaped(fields.take(at + 1).last() ?? "")
}

/// The note a page of an import already made: the one its file came in as, or — for a page a
/// migration brings — the one its address where it came from made, so a page whose words changed
/// there since is still the same note.
fn note_of(nb: Notebook, page: File, came_from: Map<Text>) -> Option<Note> {
    let address = record_field(came_from.get(page.name) ?? "", 4)
    nb.notes.find(n -> n.source == page.url or address != "" and n.page == address)
}

/// The note a page of an import stands under: the note of the page its record says it stood
/// under there, else the note of the page whose folder its own path names — `Q3 plan/Ideas.md`
/// under `Q3 plan.md`.
fn under_note(nb: Notebook, page: File, record: Text) -> Option<Note> {
    let above = record_field(record, 5)
    if above != "" {
        let known = nb.notes.find(n -> n.page == above)
        if known != .none {
            return known
        }
    }
    nb.notes.find(n -> n.origin == "{folder_of(page.name)}.md")
}

/// `field` with the escapes a migration writes: a backslash, a tab, a line break and a carriage
/// return, each as the two characters that stand for it.
fn unescaped(field: Text) -> Text {
    let out = ""
    let escaped = false
    for ch in field.split("") {
        if escaped {
            if ch == "t" {
                out = "{out}\t"
            } else if ch == "n" {
                out = "{out}\n"
            } else if ch == "r" {
                out = "{out}\r"
            } else {
                out = "{out}{ch}"
            }
            escaped = false
        } else if ch == "\\" {
            escaped = true
        } else {
            out = "{out}{ch}"
        }
    }
    out
}

/// Files dropped on the notebook come in one at a time. A Markdown file becomes a note. An
/// archive or a Notion page listing becomes the pages it holds, whether the notebook's own
/// written out or another app's export. One action, so undo takes the whole drop back at once.
action import_dropped(nb: Notebook, files: List<File>) (
    icon: .file_plus,
    label: "Import files",
    did: "imported a file",
) {
    for file in files {
        if file.media == "application/zip" or file.media == "application/json" {
            import_archive(nb, file)
        } else { import_markdown(nb, file) }
    }
}

/// The title a page of an export is named by before what it says is read: its own file's name —
/// and nothing for a page the export never titled (`Untitled 1a2b3c4d`), which is called what a
/// titleless note is called until its heading names it.
fn page_name(name: Text) -> Text {
    if untitled_name(name) { "" } else { stem_of(name) }
}

/// The folder the page at `path` stands in, as a page's own folder names it: nothing at the top
/// of the archive, and `Home/` for `Home/Ideas.md`.
fn folder_at(path: Text) -> Text {
    let folder = folder_of(path)
    if folder == "" { "" } else { "{folder}/" }
}

/// The notebook's window: the notes as a tree in the sidebar, the one chosen beside it.
view notebook(nb: Notebook) {
    // The note the window shows, kept by the window: the first note until a person chooses
    // another, and the one a link, a breadcrumb or a search shows.
    state open_note: Option<Note> = nb.notes.first()
    // The open note's headings, as its editor reports them, and the heading a person last chose
    // in the map of them: what the page shows of them without reading the whole note.
    state format_ask: Option<Text> = .none
    state asked: Int = 0
    state heading_lines: List<Text> = []
    state heading_levels: List<Int> = []
    state reveal: Option<Text> = .none
    // Collections share one selection. A tag stays selected across a rename.
    state collection: Text = ""
    let selected = if open_note == .none { collection } else { "" }
    let by_tag = nb.tags.find(t -> "tag:{t.id()}" == selected)
    let filtered = selected == "pinned" or selected == "archived"
    on show(x: Note): set(open_note, x).then(set(collection, ""))
    std.tree(
        nb,
        nb.notes,
        opened: open_note,
        shows_collection: filtered or by_tag != .none,
        parent: n -> n.parent,
        depth: n -> .some(depth_of(n)),
        branch: n -> holds_any(nb, n),
        label: n -> meta(n).title,
        place: (moved, parent, before) -> move_to(nb, moved, parent, before),
        place_after: (moved, x) -> move_after(nb, moved, x),
        add: add_child,
        path: n -> meta(n).title,
        row: note_node,
        head: notebook_head,
        drop_files: files -> import_dropped(nb, files),
        finds: words -> search_notebook(nb, words),
    ) {
        tools: {
            if let n = open_note {
                note_tools(n, format_ask, asked)
            }
        }
        // What the tree cannot hold: the open note's headings under it, the notebook's tags,
        // and the page beside it.
        below: {
            let pinned_count = collection_notes(nb, "pinned").count()
            let archived_count = collection_notes(nb, "archived").count()
            // Keep the tree reachable even when the open note has a long outline.
            // The entry and the collection rows scroll together on short screens.
            ui.Scroll(
                max_height: (space.height * 0.32).min(19.0) * space.rem,
                reveals_focus: true,
                shows_bar: true,
            ) {
                stack(gap: .tight) {
                    ui.SectionDivider()
                    if open_note != .none {
                        note_outline(heading_lines, heading_levels, reveal)
                    }
                    if pinned_count > 0 or archived_count > 0 or filtered or not nb.tags.is_empty() {
                        ui.NavList(selected: selected) {
                            on select(key: Text): set(
                                    collection,
                                    if key == selected { "" } else { key },
                                )
                                .then(
                                    set(
                                        open_note,
                                        if key == selected {
                                            nb.notes.filter(n -> not n.archived).first()
                                        } else { .none },
                                    ),
                                )
                            if pinned_count > 0 or selected == "pinned" {
                                ui.NavItem(
                                    "pinned",
                                    "Pinned",
                                    icon: .pin,
                                    count: if pinned_count > 0 { pinned_count },
                                )
                            }
                            if archived_count > 0 or selected == "archived" {
                                ui.NavItem(
                                    "archived",
                                    "Archived",
                                    icon: .archive,
                                    count: if archived_count > 0 { archived_count },
                                )
                            }
                            if not nb.tags.is_empty() {
                                ui.NavSection("Tags", collapsible: true) {
                                    for t in nb.tags {
                                        let total = tagged_count(nb, t)
                                        ui.NavItem(
                                            "tag:{t.id()}",
                                            t.name,
                                            icon: .tag,
                                            item: t,
                                            count: if total > 0 { total },
                                        ) {
                                            menu: {
                                                ui.MenuItem("Rename", icon: .pencil) {
                                                    on choose: rename_tag(nb, t)
                                                }
                                                ui.MenuItem(
                                                    "Delete",
                                                    icon: .trash,
                                                    destructive: true,
                                                ) {
                                                    on choose: delete_tag(nb, t)
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    std.add_entry("New tag", new_tag(nb))
                }
            }
        }
        doc: {
            if let n = open_note {
                note_page(n, heading_lines, heading_levels, reveal, format_ask, asked)
            } else if filtered {
                filtered_notes(nb, selected)
            } else if let t = by_tag {
                notes_tagged(nb, t)
            }
        }
    }
}

/// How many of the notebook's notes carry the tag `t`: what its row beside the tree counts.
fn tagged_count(nb: Notebook, t: Tag) -> Int {
    nb.notes.filter(n -> n.tags.any(x -> x == t.name)).count()
}

/// A pin stays on the note through archiving, but the note returns to Pinned
/// only once restored. Both the sidebar counts and places use this selection.
fn collection_notes(nb: Notebook, mode: Text) -> List<Note> {
    if mode == "archived" {
        nb.notes.matching(Note.archived)
    } else if mode == "pinned" {
        nb.notes.matching(Note.pinned).filter(n -> not n.archived)
    } else { nb.notes.filter(n -> not n.archived) }
}

/// Open a pinned collection from a summary card in another app.
view pinned_notes(nb: Notebook) {
    ui.NavShell(content_kind: .page, title: meta(nb).title) {
        content: {
            filtered_notes(nb, "pinned")
        }
    }
}

/// Notes filtered by Pinned or Archived state.
view filtered_notes(nb: Notebook, mode: Text) {
    let held = collection_notes(nb, mode)
    stack(gap: .group) {
        text(if mode == "archived" { "Archived notes" } else { "Pinned notes" }, role: .title)
        if held.is_empty() {
            ui.EmptyState(
                if mode == "archived" { "No archived notes" } else { "No pinned notes" },
                icon: if mode == "archived" { .archive } else { .pin },
            )
        } else {
            ui.VirtualList(selection_follows_focus: true, in_column: true) {
                on select(x: Note): open(x, front: false)
                on activate(x: Note): open(x)
                for n in held {
                    ui.ListItem(item: n) {
                        note_row(n)
                    }
                }
            }
        }
    }
}

/// The notes carrying the tag `t`, each opening it: what the window shows when a tag is chosen
/// beside the tree. Choosing one opens it and leaves the tag's list.
view notes_tagged(nb: Notebook, t: Tag) {
    let held = nb.notes.filter(n -> n.tags.any(x -> x == t.name))
    stack(gap: .group) {
        text(t.name, role: .title)
        if held.is_empty() {
            ui.EmptyState("Nothing carries {t.name} yet", icon: .tag)
        } else {
            ui.VirtualList(selection_follows_focus: true, in_column: true) {
                on select(x: Note): open(x, front: false)
                on activate(x: Note): open(x)
                for n in held {
                    ui.ListItem(item: n) {
                        note_row(n)
                    }
                }
            }
        }
    }
}

/// The open note's headings, under the tree: choosing one shows that heading of the note beside
/// it. Nothing stands there while the note has no headings.
view note_outline(headings: List<Text>, levels: List<Int>, reveal: State<Option<Text>>) {
    std.headings("Outline", headings, levels, reveal)
}

/// The notebook's controls in the sidebar's header, given the note open beside the tree: its own
/// menu, which holds the open note's commands too. What makes a note is the window's primary
/// action, which the bar offers once, so no button of the head's draws it again; a note under
/// the open one is in that menu, and a row's hover offers the same under the note it will stand
/// in (`add_child`).
view notebook_head(open: Option<Note>) {
    notebook_menu(open)
}

/// The notebook's own commands: a Markdown file or a zip of them in, and — while a note is
/// open — a note under it and a picture into it. What it writes goes through the system's one
/// Export…, which lists every format the notebook and the open note publish. They stand in the
/// sidebar's header, where the notebook's controls stand, so the page keeps no file control of
/// its own and every command has one place at every width.
view notebook_menu(open: Option<Note>) {
    // The notebook is read where a command runs, never where the button draws: the head stands
    // with the window's first frame, before the store answers a read of the notebook.
    ui.MenuButton("File", icon: .file_plus, role: .plain, size: .small) {
        ui.MenuItem("Import Markdown…", icon: .file_plus) {
            on choose: file.choose(import_markdown(root Notebook), accept: ["text/markdown"])
        }
        ui.MenuItem("Import a Notion export or a zip of Markdown…", icon: .file_plus) {
            on choose: file.choose(
                import_archive(root Notebook),
                accept: ["application/zip", "application/json"],
            )
        }
        if let n = open {
            ui.MenuSeparator()
            ui.MenuItem("New sub-note", icon: .plus) {
                on choose: new_child(n)
            }
            ui.MenuItem("Insert an image…", icon: .image) {
                on choose: file.choose(
                    place_image(n),
                    accept: ["image/png", "image/jpeg", "image/webp"],
                )
            }
        }
    }
}

/// The control a row shows while it is hovered: a note inside it.
view add_child(n: Note) {
    ui.Button("New sub-note", icon: .plus, icon_only: true, role: .plain, size: .small) {
        on press: new_child(n)
    }
}

/// When the notebook takes the page, show enough of each note to recognise
/// it before opening it. Beside the editor, keep the outline compact.
view note_node(n: Note) {
    ui.TreeViewRow(
        icon: if n.pinned { .pin } else { .file_text },
        secondary: if space.compact { n.body.excerpt },
    )
}

/// The notes on their own, as a place shows them: each note a row, in the notebook's
/// order, opening beside the list. None of the window's tree, editor or bar is around them.
view notes(nb: Notebook) {
    state narrowed: Text = ""
    let entries = collection_notes(nb, narrowed)
    stack(fill, gap: .none) {
        if not nb.notes.is_empty() {
            row(padding: .related) {
                ui.ToggleGroup(
                    label: meta(nb).title,
                    selected: if narrowed == "pinned" {
                        1
                    } else if narrowed == "archived" { 2 } else { 0 },
                    fill: true,
                    max: 26rem,
                ) {
                    ui.Segment("All notes") {
                        on press: set(narrowed, "")
                    }
                    ui.Segment(Note.pinned.label) {
                        on press: set(narrowed, "pinned")
                    }
                    ui.Segment(Note.archived.label) {
                        on press: set(narrowed, "archived")
                    }
                }
            }
        }
        if nb.notes.is_empty() {
            ui.EmptyState("No notes yet", icon: .file_text, action: "New note") {
                on act: new_note(nb)
            }
        } else if entries.is_empty() {
            ui.EmptyState(
                if narrowed == "pinned" {
                    "No pinned notes"
                } else if narrowed == "archived" {
                    "No archived notes"
                } else { "No matching notes" },
                icon: if narrowed == "pinned" { .pin } else { .archive },
            )
        } else {
            ui.VirtualList(selection_follows_focus: true, in_column: true) {
                on select(x: Note): open(x, front: false)
                on activate(x: Note): open(x)
                for n in entries {
                    ui.ListItem(item: n) {
                        note_row(n)
                    }
                }
            }
        }
    }
}

/// Outside the tree, keep the parent in sight so equally named notes are distinguishable.
/// The row caps the parent's width and leaves the excerpt for the note's own words.
view note_row(n: Note) {
    ui.ListRow(
        title: meta(n).title,
        wrap_title: true,
        icon: if n.archived { .archive } else { .file_text },
        emphasized: true,
        meta: if let parent = n.parent { meta(parent).title },
        secondary: n.body.excerpt,
        mark: if n.pinned { .pin },
    )
}

/// Related notes are destinations. Keep their names distinct from the
/// excerpt even when the reader has little height to spare.
view related_note(n: Note, backlink: Bool) {
    ui.ListRow(
        title: meta(n).title,
        item: n,
        emphasized: true,
        secondary: n.body.excerpt,
        wrap_title: true,
        icon: if backlink { .link } else if n.pinned { .pin } else { .file_text },
    ) {
        on activate: open(n)
    }
}

/// A note's window of its own: its page, as a document the window is for.
view note_editor(n: Note) {
    state format_ask: Option<Text> = .none
    state asked: Int = 0
    state heading_lines: List<Text> = []
    state heading_levels: List<Int> = []
    state reveal: Option<Text> = .none
    ui.NavShell(content_kind: .document, title: meta(n).title) {
        leading: {
            note_tools(n, format_ask, asked)
        }
        content: {
            std.document_page {
                note_page(n, heading_lines, heading_levels, reveal, format_ask, asked)
            }
        }
    }
}

/// Keep formatting in the window row as the note scrolls in either presentation.
template view note_tools(n: Note, format_ask: State<Option<Text>>, asked: State<Int>) {
    ui.Toolbar {
        ui.ToolbarButton("Text style", icon: .type, priority: 22) {
            menu: {
                ui.MenuItem("Body text", icon: .type) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "heading:0:{asked + 1}"))
                }
                ui.MenuItem("Heading 1", icon: .heading_1) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "heading:1:{asked + 1}"))
                }
                ui.MenuItem("Heading 2", icon: .heading_2) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "heading:2:{asked + 1}"))
                }
                ui.MenuSeparator()
                ui.MenuItem("Quote", icon: .quote) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "quote:{asked + 1}"))
                }
                ui.MenuItem("Callout", icon: .sparkles) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "callout:{asked + 1}"))
                }
                ui.MenuItem("Code block", icon: .file_code) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "codeblock:{asked + 1}"))
                }
                ui.MenuSeparator()
                ui.MenuItem("Divider", icon: .minus) {
                    on choose: set(asked, asked + 1).then(set(format_ask, "divider:{asked + 1}"))
                }
            }
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Bold", icon: .bold, key: "Ctrl+B", priority: 20) {
            on press: set(asked, asked + 1).then(set(format_ask, "bold:{asked + 1}"))
        }
        ui.ToolbarButton("Italic", icon: .italic, key: "Ctrl+I", priority: 19) {
            on press: set(asked, asked + 1).then(set(format_ask, "italic:{asked + 1}"))
        }
        ui.ToolbarButton("Strikethrough", icon: .strikethrough, priority: 18) {
            on press: set(asked, asked + 1).then(set(format_ask, "strike:{asked + 1}"))
        }
        ui.ToolbarButton("Inline code", icon: .code, priority: 17) {
            on press: set(asked, asked + 1).then(set(format_ask, "code:{asked + 1}"))
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Checklist", icon: .circle_check, priority: 21) {
            on press: set(asked, asked + 1).then(set(format_ask, "checklist:{asked + 1}"))
        }
        ui.ToolbarButton("Bulleted list", icon: .list, priority: 14) {
            on press: set(asked, asked + 1).then(set(format_ask, "bullets:{asked + 1}"))
        }
        ui.ToolbarButton("Numbered list", icon: .list_ordered, priority: 12) {
            on press: set(asked, asked + 1).then(set(format_ask, "numbers:{asked + 1}"))
        }
        ui.ToolbarSeparator()
        ui.ToolbarButton("Note actions", icon: .ellipsis_vertical, priority: 10) {
            menu: {
                ui.MenuItem("Copy link", icon: .link) {
                    on choose: copy_link(n)
                }
                ui.MenuItem(
                    if n.pinned { "Unpin" } else { "Pin" },
                    icon: if n.pinned { .pin_off } else { .pin },
                ) {
                    on choose: pin(n)
                }
                ui.MenuSeparator()
                ui.MenuItem(if n.archived { "Restore" } else { "Archive" }, icon: .archive) {
                    on choose: archive(n)
                }
            }
        }
    }
}

/// The open note: its title, where it stands and when it was written, its tags as chips and its
/// reactions, its body, what links to it and its discussion (its history is the window's, under
/// the window bar's History). Its body's `[[` writes a link to another of the notebook's notes.
/// Its editor reports the note's headings — their words and how deep each stands — which the
/// window's map of them is drawn from, and shows the heading a person chose there.
template view note_page(
    n: Note,
    headings: State<List<Text>>,
    heading_levels: State<List<Int>>,
    reveal: State<Option<Text>>,
    format_ask: State<Option<Text>>,
    asked: State<Int>,
) {
    let nb = root Notebook
    state linking: Bool = false
    state link_text: Text = ""
    // How many notes stood under this one before a `/page` was chosen, and how many pages this
    // open note has made: the note the press made is the one that comes at that place among
    // them, and the editor writes the block it reported as the link to it. The ask count tells
    // one page from the next.
    state page_place: Int = 0
    state page_ask: Int = 0
    state children_open: Bool = true
    state backlinks_open: Bool = true
    let sub_notes: List<Note> = nb.notes.filter(x -> x.parent == n and not x.archived)
    let backlinks: List<Note> = nb.notes.filter(
        other -> other != n
            and not other.archived
            and (other.body.references.any(r -> r == n)
                or n.title.trim() != ""
                    and other.body.text.lower().contains(n.title.trim().lower())),
    )
    // Keep the title and body together even when the tags wrap.
    std.document_blocks {
        if nb.notice != "" {
            ui.Banner("Notes", message: nb.notice, kind: .info, action: "Dismiss") {
                on act: dismiss_notice(nb)
            }
        }
        if n.archived {
            ui.Banner("This note is archived", kind: .info, icon: .archive, action: "Restore") {
                on act: archive(n, false)
            }
        }
        // The editor already leaves a line for writing. Keep its facts
        // and tags with the text, before the break for related notes.
        stack(gap: .related) {
            // Leave the full line to navigation on a narrow page.
            if let parent = n.parent {
                let places = if space.compact { [parent] } else { above(n) }
                ui.Breadcrumb(parents_only: true) {
                    for a in places {
                        ui.BreadcrumbSegment(meta(a).title) {
                            on activate: open(a)
                        }
                    }
                    ui.BreadcrumbSegment(meta(n).title)
                }
            }
            ui.TextInput(bind: n.title, title: true, placeholder: "Untitled")
            if n.service != "" {
                if n.by == "" {
                    text("From {n.service}", role: .caption, secondary: true)
                } else {
                    text("From {n.service} by {n.by}", role: .caption, secondary: true)
                }
            }
            // What `[[` offers: the notebook's notes that hold what is typed in it, asked of the
            // store as it is typed and handed a page at a time, and none at all while the picker is
            // closed. Its `/` menu offers a picture and a page of this note's own, which only the
            // app can give it: one asks the person for a file, the other makes a note. A picture is
            // written where the person is writing; the words of the block a page was made from
            // become the link to that page, which every reader opens.
            // Leave a line to continue a short note. Keep the same
            // writing area as the first child is added or removed.
            ui.BlockEditor(
                bind: n.body,
                placeholder: "Write something",
                min_lines: 2,
                size: 16.0,
                links: if linking { nb.notes.matching(link_text).take(48) } else { [] },
                reveal: reveal,
                format: format_ask,
                slash: ["image", "page"],
                insert: if n.chosen == "" { .none } else { .some("{n.chosen}:{n.chosen_count}") },
                link: if page_ask == 0 { .none } else { .some("{page_ask}") },
                link_to: nb.notes.filter(x -> x.parent == n).at(page_place),
            ) {
                on links_open(open): set(linking, open)
                on links_query(text): set(link_text, text)
                // A picture pasted or dropped into the body is in it already, where the caret was:
                // the note keeps its name beside the address its bytes were kept at.
                on image(picture): keep_image(n, picture)
                on slash_image: file.choose(
                    place_image(n),
                    accept: ["image/png", "image/jpeg", "image/webp"],
                )
                // A page made from a block is titled with its words, as the words stand: what a
                // person wrote in the block names the page it became. The editor wrote down the
                // block the words stood in, and the note the press made is the next one under this
                // one; the ask makes that block the link to it.
                on slash_page(words): set(page_place, nb.notes.count(x -> x.parent == n))
                    .then(set(page_ask, page_ask + 1))
                    .then(new_child(n, words))
                on headings(words, levels): set(headings, words).then(set(heading_levels, levels))
            }
            for f in refused_pictures(n) {
                ui.StatusLine(f, status: .warning)
            }
            note_details(n)
        }
        std.after_body {
            if not sub_notes.is_empty() {
                ui.DisclosureRow("Sub-notes ({sub_notes.len()})", expanded: children_open) {
                    on toggle(open: Bool): set(children_open, open)
                    trailing: {
                        add_child(n)
                    }
                    for child in sub_notes {
                        related_note(child, backlink: false)
                    }
                }
            }
            if not backlinks.is_empty() {
                ui.DisclosureRow("Backlinks ({backlinks.len()})", expanded: backlinks_open) {
                    on toggle(open: Bool): set(backlinks_open, open)
                    for b in backlinks {
                        related_note(b, backlink: true)
                    }
                }
            }
            std.linked(n, compact: true, without: discussion.said_about(n))
            discussion.thread(n)
        }
    }
}

/// What the host said of each picture the note shows and it did not keep: the file's name and
/// the limit it passed, as one line per picture, so a note never shows a picture that reads as
/// nothing without saying why.
fn refused_pictures(n: Note) -> List<Text> {
    let said: List<Text> = []
    for address in n.images.keys() {
        let hash = if let at = address.find("://") {
            address.slice(at + 3, address.len())
        } else { address }
        if let refusal = workspace.content.refusals.find(r -> r.hash == hash) {
            let name = n.images.get(address) ?? ""
            said = [
                said,
                [
                    "The host didn't keep {name}: it is more than the {std.size(refusal.allowed, .mib)} this host keeps of one file.",
                ],
            ]
                .flat_map(x -> x)
        }
    }
    said
}

/// Keep each date and its label together when the facts wrap.
view note_details(n: Note) {
    state tagging: Option<Note> = .none
    state draft: Text = ""
    let start = set(draft, "").then(set(tagging, .some(n)))
    let close = set(tagging, .none).then(set(draft, ""))
    let apply = tag(n, draft).then(close)
    let nb = root Notebook
    let made = created(n)?.at
    let edited = updated(n)?.at
    let count = n.body.text.words()
    let boxes = n.body.checkboxes
    let tasks_done = boxes.count(done -> done)
    let tasks_total = boxes.len()
    // Typing a title and the first lines is part of creating the note.
    // Avoid a second "just now" beside the creation time.
    let shows_edited = if let start = made {
        if let last = edited { (last - start).seconds() >= 45 } else { false }
    } else { edited != .none }
    // A page another service held before this notebook arrived here when it was imported: its
    // arrival is a move, which the line says rather than naming it a day it was written.
    let made_said = if n.service == "" { "Created" } else { "Moved here" }
    let entering = tagging == .some(n)
    ui.Swapped(shown: "{entering}", motion: .brisk) {
        if entering {
            row(gap: .tight, align: .center, max: 28rem) {
                ui.TextInput(bind: draft, placeholder: "Tag name", autofocus: true, fill) {
                    on submit: if draft.trim() != "" { apply } else { set(draft, "") }
                    on cancel: close
                }
                ui.Button(
                    "Add tag",
                    icon: .check,
                    icon_only: true,
                    role: .primary,
                    enabled: draft.trim() != "",
                    description: "Enter a tag name",
                ) {
                    on press: apply
                }
                ui.Button("Cancel", icon: .x, icon_only: true, role: .plain) {
                    on press: close
                }
            }
        } else {
            // A wrapped line of controls can sit close to the facts without
            // running the date and the word count together.
            row(gap: if space.compact { .tight } else { .sibling }, align: .center, wrap: true) {
                row(gap: .sibling, align: .center, wrap: true) {
                    if n.pinned and made == .none {
                        ui.Icon(.pin, size: .small, secondary: true)
                    }
                    // When it was made — and, for a page brought here from another service, when it
                    // arrived — then when it was written since; who made it is the window's History's
                    // to say.
                    if let at = made {
                        row(gap: .tight, align: .center) {
                            if n.pinned {
                                ui.Icon(.pin, size: .small, secondary: true)
                            }
                            text(made_said, role: .caption, secondary: true)
                            ui.Time(at, role: .caption, secondary: true)
                        }
                    }
                    if shows_edited {
                        if let at = edited {
                            row(gap: .tight) {
                                text("Edited", role: .caption, secondary: true)
                                ui.Time(at, role: .caption, secondary: true)
                            }
                        }
                    }
                    if tasks_total > 0 {
                        row(gap: .tight, align: .center) {
                            ui.ProgressRing(
                                tasks_done.to_float() / tasks_total.to_float(),
                                size: .small,
                            )
                            text("{tasks_done}/{tasks_total} done", role: .caption, secondary: true)
                        }
                    }
                    // On a phone, give short checklists room for progress and
                    // actions. Longer documents still show their reading time.
                    if count > 0 and (tasks_total == 0 or not space.compact or count >= 200) {
                        let mins = (count + 199) / 200
                        if count == 1 {
                            text("1 word", role: .caption, secondary: true)
                        } else {
                            text("{count} words", role: .caption, secondary: true)
                            if count >= 200 {
                                row(gap: .tight, align: .center) {
                                    ui.Icon(.clock, size: .small, secondary: true)
                                    text("{mins} min read", role: .caption, secondary: true)
                                }
                            }
                        }
                    }
                }
                // Keep the tags and their controls together when the facts leave
                // only part of a line. A longer set of tags can still wrap inside.
                row(gap: .related, align: .center, wrap: true) {
                    for t in n.tags {
                        // A deleted tag no longer belongs to any note.
                        if nb.tags.any(x -> x.name == t) {
                            ui.Chip(t) {
                                on remove: untag(n, t)
                            }
                        }
                    }
                    if nb.tags.is_empty() {
                        ui.Button(
                            "Tag note",
                            icon: .tag,
                            icon_only: true,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: start
                        }
                    } else {
                        ui.MenuButton("Tag", icon: .tag, size: .small, role: .plain) {
                            ui.MenuItem("New tag", icon: .plus) {
                                on choose: start
                            }
                            ui.MenuSeparator()
                            for t in nb.tags {
                                ui.MenuItem(t.name, checked: n.tags.contains(t.name)) {
                                    on choose: if n.tags.contains(t.name) {
                                        untag(n, t.name)
                                    } else { tag(n, t.name) }
                                }
                            }
                        }
                    }
                    ui.Reactions(reactions: n.reactions) {
                        on toggle(e): react(n, e)
                    }
                }
                if n.reacted != "" {
                    text(
                        "Reacted in the native Notes: {n.reacted}",
                        role: .caption,
                        secondary: true,
                    )
                }
            }
        }
    }
}

/// The ancestor path in reading order. Compact pages only read the direct parent.
fn above(n: Note) -> List<Note> {
    if let p = n.parent { [above(p), [p]].flat_map(notes -> notes) } else { [] }
}

/// The files one note's export holds: its Markdown at `folder`/`name`, and each picture it shows
/// under that note's own `images` folder, beside the note as a reader of it finds them.
fn note_files(n: Note, name: Text, folder: Text, pages: Map<Text>) -> List<File> {
    let page = File.of_text("{folder}{name}.md", note_markdown(n, name, folder, pages))
    let pictures: List<File> = n.images
        .keys()
        .map(
            address -> {
                File.at("{folder}{name}/images/{picture_name(n, address)}", address)
            },
        )
    [[page], pictures].flat_map(files -> files)
}

/// A note as Markdown: its title, then its body, each picture it shows under `name`'s own
/// `images` folder — a path relative to the note, as a reader of the file follows it, in angle
/// brackets so a name holding a space or a parenthesis reads as the path it is — and each
/// note it links to a link to that note's page, at the path from the folder it is written in.
fn note_markdown(n: Note, name: Text, folder: Text, pages: Map<Text>) -> Text {
    let body = n.body.markdown(links: pages_linked(n, pages), from: folder).trim()
    for address in n.images.keys() {
        body = body.replace("]({address})", "](<{name}/images/{picture_name(n, address)}>)")
    }
    let title = n.title.trim()
    if title == "" {
        return body
    }
    if body == "# {title}" or body.starts_with("# {title}\n") {
        return body
    }
    if body == "" {
        return "# {title}"
    }
    "# {title}\n\n{body}"
}

/// The name a picture of `n` stands under in an export: the name it was taken in as, and — while
/// another picture of the note is called that too — its place among them (`fox-2.png`).
fn picture_name(n: Note, address: Text) -> Text {
    let name = base_name(n.images.get(address) ?? "image")
    let keys = n.images.keys()
    let same = keys
        .take(keys.index_of(address) ?? 0)
        .filter(k -> base_name(n.images.get(k) ?? "image") == name)
    if same.is_empty() {
        name
    } else {
        "{stem_of(name)}-{same.len() + 1}{extension_of(name)}"
    }
}

fn within(items: List<Note>, place: Option<Note>, top: Note) -> Bool {
    if let p = place {
        p == top or items.ancestors(p, .parent).any(a -> a == top)
    } else { false }
}

/// `n` as a note of its own under `parent`: what a copy of it says, without the notes under it.
fn copied(n: Note, parent: Option<Note>) -> Note {
    Note(title: n.title, body: n.body, parent: parent, pinned: n.pinned)
}

/// The name a note is saved as: its title, a dash for each character a file name cannot keep — a
/// path's own, a heading's, and the brackets a Markdown link writes its path in — and "Note"
/// while its title is nothing a file can be called.
fn file_name(n: Note) -> Text {
    let safe = n.title
        .trim()
        .replace("/", "-")
        .replace("\\", "-")
        .replace(":", "-")
        .replace("\n", "-")
        .replace("<", "-")
        .replace(">", "-")
    if safe == "" or safe == "." or safe == ".." { std.say("Note") } else { safe }
}

/// The page each note `n` links to is written at, by the note's id: what its links name, so a
/// reader of the file follows one to the file of the note it spoke of — the one its title gave
/// it, or the place it took among the notes of that title.
fn pages_linked(n: Note, pages: Map<Text>) -> Map<Text> {
    let links: Map<Text> = Map<Text>()
    for referred in n.body.references {
        if let path = pages.get(referred.id) { links.put(referred.id, path) }
    }
    links
}

/// The name at the end of a path: a file's own name, not the folders it stands in
/// (`Notes/Meeting.md` is `Meeting.md`).
fn base_name(path: Text) -> Text {
    path.split("/").last() ?? path
}

/// The folder a path stands in (`Notes/Meeting.md` is `Notes`), and nothing at the top.
fn folder_of(path: Text) -> Text {
    let parts = path.split("/")
    if parts.len() <= 1 { "" } else { parts.take(parts.len() - 1).join("/") }
}

/// A file's name without its extension: `fox.png` is `fox`, and `a.plan.md` is `a.plan`.
fn stem_of(name: Text) -> Text {
    let parts = base_name(name).split(".")
    if parts.len() <= 1 { base_name(name) } else { parts.take(parts.len() - 1).join(".") }
}

/// The extension a file's name gives it, the dot included: `.png` for `fox.png`, and nothing.
fn extension_of(name: Text) -> Text {
    let parts = base_name(name).split(".")
    if parts.len() <= 1 { "" } else { ".{parts.last() ?? ""}" }
}

/// Whether an export named the page at `name` one it never titled: Notion writes
/// `Untitled <id>`, a run of hex digits after the word, for a page the person left without a
/// title, and what the page says names it instead.
fn untitled_name(name: Text) -> Bool {
    let stem = stem_of(name)
    if not stem.starts_with("Untitled ") {
        return false
    }
    let rest = stem.slice("Untitled ".len(), stem.len())
    rest.len() >= 8 and hex_digits(rest)
}

/// Whether `text` is only hex digits: the run an export names an untitled page by.
fn hex_digits(text: Text) -> Bool {
    for ch in text.split("") {
        if not "0123456789abcdefABCDEF".contains(ch) {
            return false
        }
    }
    true
}

/// The data files an export wrote beside the page at `page`: the `.csv` files of its own folder
/// called what the page is called, or that and one more word (`Q3 plan Tasks.csv`, the database
/// `Tasks` of the page `Q3 plan`). In name order, so the same export reads the same way twice.
fn csv_beside(page: Text, names: List<Text>) -> List<Text> {
    let folder = folder_of(page)
    let stem = stem_of(page)
    let beside = names.filter(
        n -> folder_of(n) == folder
            and extension_of(n).lower() == ".csv"
            and database_of(stem_of(n), stem),
    )
    beside.sort_by(n -> n)
}

/// Whether the file called `name` is a database of the page called `stem`: the page's own name,
/// or that and one more word (`Tasks`, `Tasks 2`).
fn database_of(name: Text, stem: Text) -> Bool {
    name == stem or name.starts_with("{stem} ") or name.starts_with("{stem}_")
}

/// `csv` as a Markdown table: its first row the header, then one line for each row after it. A
/// quoted field keeps the commas and line breaks it holds, as RFC 4180 has them; a table's cell
/// writes a line break as a space and a `|` escaped, so the cell ends where it should, and a row
/// of nothing is left out. `.none` when the file states no field at all, or holds more than a
/// note's table takes (a database of 64 000 characters is a page of a document, not a note).
fn csv_table(csv: Text) -> Option<Text> {
    if csv.len() > 64000 {
        return .none
    }
    let rows = csv_rows(csv)
    let header = rows.first() ?? []
    if header.is_empty() {
        return .none
    }
    let width = header.len()
    let table = "{table_row(header, width)}\n{table_rule(width)}\n"
    let heading = true
    for row in rows {
        if heading {
            heading = false
        } else if not empty_row(row) {
            table = "{table}{table_row(row, width)}\n"
        }
    }
    .some(table)
}

/// The rows `csv` holds, each its fields: comma apart, and a quoted field kept whole — its commas,
/// its line breaks, and `""` as the one quote it writes.
fn csv_rows(csv: Text) -> List<List<Text>> {
    let rows: List<List<Text>> = []
    let row: List<Text> = []
    let field = ""
    let quoted = false
    let just_closed = false
    for ch in csv.split("") {
        if quoted {
            if ch == "\"" {
                quoted = false
                just_closed = true
            } else {
                field = "{field}{ch}"
            }
        } else if just_closed and ch == "\"" {
            // `""` inside a quoted field writes one quote, and the quote goes on.
            field = "{field}\""
            quoted = true
            just_closed = false
        } else {
            just_closed = false
            if ch == "\"" {
                quoted = true
            } else if ch == "," {
                row = [row, [field]].flat_map(fields -> fields)
                field = ""
            } else if ch == "\n" {
                row = [row, [field]].flat_map(fields -> fields)
                if not empty_row(row) {
                    rows = [rows, [row]].flat_map(held -> held)
                }
                row = []
                field = ""
            } else if ch != "\r" {
                field = "{field}{ch}"
            }
        }
    }
    row = [row, [field]].flat_map(fields -> fields)
    if not empty_row(row) {
        rows = [rows, [row]].flat_map(held -> held)
    }
    rows
}

/// Whether `row` states nothing: no field, or only fields of space.
fn empty_row(row: List<Text>) -> Bool {
    row.filter(field -> not field.trim().is_empty()).is_empty()
}

/// One row of a Markdown table `width` cells wide: each field as a cell, and a missing field an
/// empty one, so every row of a table ends where its header does.
fn table_row(fields: List<Text>, width: Int) -> Text {
    let cells = padded_cells(fields.take(width).map(field -> table_cell(field)), width)
    let joined = cells.join("|")
    "|{joined}|"
}

/// A Markdown table's rule, `width` cells wide: one run of dashes under each header cell.
fn table_rule(width: Int) -> Text {
    let cells = padded_cells([], width).map(cell -> " --- ")
    let joined = cells.join("|")
    "|{joined}|"
}

/// `cells` made `width` of them: an empty cell for each the row holds fewer than the table is
/// wide.
fn padded_cells(cells: List<Text>, width: Int) -> List<Text> {
    if cells.len() >= width {
        cells
    } else {
        padded_cells([cells, [" "]].flat_map(held -> held), width)
    }
}

/// A Markdown table cell of `field`: its pipe escaped, its line breaks written as spaces, and a
/// space at each side of it.
fn table_cell(field: Text) -> Text {
    let escaped = field.trim().replace("\\", "\\\\").replace("|", "\\|")
    let flat = escaped.replace("\n", " ").replace("\r", " ")
    " {flat} "
}

/// The words of a Markdown document's first heading, when it has one.
fn first_heading(markdown: Text) -> Option<Text> {
    for line in markdown.split("\n") {
        let trimmed = line.trim()
        if trimmed.starts_with("# ") {
            let title = trimmed.slice(2, trimmed.len()).trim()
            if not title.is_empty() {
                return title
            }
        }
    }
    .none
}

/// `markdown` without the heading its title already says: a note's title is its own, never a
/// first line of its body again.
fn without_heading(markdown: Text, title: Text) -> Text {
    let heading = "# {title}\n"
    if markdown.starts_with(heading) {
        return markdown.slice(heading.len(), markdown.len()).trim()
    }
    markdown.trim()
}

/// `markdown` with each picture it shows found among `pictures`, the files an export kept beside
/// the page: a path a reader of the file follows becomes the address of the picture's bytes, which
/// every device of the workspace holds.
fn pictures_shown(markdown: Text, page: Text, pictures: List<File>) -> Text {
    let shown = markdown
    let folder = folder_of(page)
    for picture in pictures {
        if let at = page_ref(folder, picture.name) {
            // An export writes the path in angle brackets, as this app's own does, so a name
            // holding a space or a parenthesis reads as the path it is.
            if shown.contains("](<{at}>)") {
                shown = shown.replace("](<{at}>)", "]({picture.url})")
            }
            if shown.contains("]({at})") {
                shown = shown.replace("]({at})", "]({picture.url})")
            }
        }
    }
    shown
}

/// `path` as a page in `folder` names it: the files beside it by their own name, and those under
/// it by the path from it (`images/fox.png` for a page in `Q3 plan`). What a page cannot
/// reach from where it stands it does not name.
fn page_ref(folder: Text, path: Text) -> Option<Text> {
    if folder == "" {
        return path
    }
    if path.starts_with("{folder}/") {
        return path.slice(folder.len() + 1, path.len())
    }
    .none
}

/// The note that ends the run `t` begins: the last note under it, or `t` itself.
fn last_below(notes: List<Note>, t: Note) -> Option<Note> {
    .some(notes.descendants(t, .parent).last() ?? t)
}

/// How deep `n` stands in the notebook: the notes it is under, counted.
fn depth_of(n: Note) -> Int {
    if let p = n.parent { 1 + depth_of(p) } else { 0 }
}

/// Whether `n` holds notes of its own, which the tree shows folded away or open.
fn holds_any(nb: Notebook, n: Note) -> Bool {
    nb.notes.filter(x -> x.parent == n).count() > 0
}
