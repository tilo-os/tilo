app so.tilo.lang.richtext "Board" (icon: .message_circle, category: .network)

/// Something to do, which messages refer to.
type Task {
    title: Text
    done: Bool = false
}

/// A message: rich text that can refer to people and tasks.
type Post {
    body: RichText
}

/// The board: its tasks and the posts about them.
type Board {
    tasks: Collection<Task>
    posts: Collection<Post>
}

root Board

default view board for Board

default view post_view for Post

row view post_row for Post

row view task_row for Task

/// Adds a task.
action add_task(b: Board, title: Text) -> Task {
    b.tasks.insert(Task(title: title))
}

/// Posts when the standup is: a time each reader reads in their own zone.
action schedule(b: Board, at: Time) -> Post {
    b.posts.insert(Post(body: RichText("Standup at ", at)))
}

/// Renames a task.
action rename(t: Task, title: Text) {
    t.title = title
}

/// Takes a task off the board.
action drop_task(b: Board, t: Task) {
    b.tasks.remove(t)
}

/// Posts a message, when it says something.
action post(b: Board, body: RichText) {
    if not body.is_empty() { b.posts.insert(Post(body: body)) }
}

/// Posts what an HTML text says: its paragraphs, its marks and links, and the pictures it names.
action post_html(b: Board, html: Text) -> Post {
    let said = RichText.from_html(html)
    b.posts.insert(Post(body: said))
}

/// How many posts the board holds.
action post_count(b: Board) -> Int {
    b.posts.len()
}

/// Posts plain text.
action say_text(b: Board, text: Text) -> Post {
    b.posts.insert(Post(body: RichText(text)))
}

/// Posts a message saying who will look at a task: the invoker.
action take(b: Board, t: Task) -> Post {
    b.posts.insert(Post(body: RichText(invoker, " will look at ", t, ".")))
}

/// Changes what a post says.
action edit(p: Post, body: RichText) {
    p.body = body
}

/// Anchors a comment to the `start`th to `end`th character of the paragraph at `anchor`: the
/// mark is written in the same change as the comment it stands for, so the two always agree.
action anchor(p: Post, anchor: Text, start: Int, end: Int) {
    p.body = p.body.marked(name: "comment", value: "c-1", at: anchor, start: start, end: end)
}

/// Adds a line after what a post says, keeping it.
action append(p: Post, line: Text) {
    p.body = p.body.appended(RichText(line))
}

/// Adds a reference to a task at the end of what a post says.
action refer(p: Post, t: Task) {
    p.body = RichText(p.body, " see ", t)
}

/// Puts a task under what a post says, as a card of it where the post is drawn.
action embed(p: Post, t: Task) {
    p.body = RichText(p.body, RichText.embed(t))
}

/// Posts a line and a card of `t` under it: the line's break ends the paragraph, so the card
/// starts the next one.
action embed_under_line(b: Board, t: Task) -> Post {
    b.posts.insert(Post(body: RichText("What to take to the market:\n", RichText.embed(t))))
}

/// Posts a line, the empty line a person left under it, and a card of `t` below that.
action embed_after_blank_line(b: Board, t: Task) -> Post {
    b.posts.insert(Post(body: RichText("What to take to the market:\n\n", RichText.embed(t))))
}

/// Posts a Markdown document as its body.
action import_body(b: Board, markdown: Text) -> Post {
    b.posts.insert(Post(body: RichText.from_markdown(markdown)))
}

/// What a post says as a Markdown document.
action markdown_of(p: Post) -> Text {
    p.body.markdown
}

/// The addresses a post's links name, in the order they stand, each once.
action links_of(p: Post) -> List<Text> {
    p.body.links
}

/// What `p` says as Markdown, each task it refers to a link to the file `folder` writes that
/// task at: a bundle of pages, where a page names another by the path it stands at.
action linked_markdown(p: Post, folder: Text) -> Text {
    let pages: Map<Text> = Map<Text>()
    let place = 0
    for t in p.body.references.of(Task) {
        place = place + 1
        pages.put(t.id, "{folder}Task {place}.md")
    }
    p.body.markdown(links: pages, from: "")
}

/// The post `markdown` says, where a link to the page `path` is the reference to `t`: what an
/// import of a bundle of pages reads.
action post_linked(b: Board, markdown: Text, t: Task, path: Text) -> Post {
    let pages: Map<Text> = Map<Text>()
    pages.put(path, t.id)
    b.posts.insert(Post(body: RichText.from_markdown(markdown, links: pages, from: "")))
}

/// What the map `p`'s tasks are named in holds under `key`, by a title: a map the code fills as
/// it runs, read as it runs.
action page_of(p: Post, key: Text) -> Option<Text> {
    let pages: Map<Text> = Map<Text>()
    for t in p.body.references.of(Task) {
        pages.put(t.title, t.id)
    }
    pages.get(key)
}

/// What a post says in a line.
action excerpt_of(p: Post) -> Text {
    p.body.excerpt
}

/// How many tasks a post refers to.
action task_count(p: Post) -> Int {
    p.body.references.of(Task).len()
}

/// How many people a post mentions.
action people_count(p: Post) -> Int {
    p.body.people.len()
}

/// The board: its posts.
view board(b: Board) {
    ui.NavShell(content_kind: .list) {
        content: {
            if b.posts.is_empty() {
                ui.EmptyState("No posts yet", icon: .file_text)
            } else {
                std.list(b.posts) { (p, at) ->
                    ui.ListItem(item: p, presence: at) {
                        post_row(p)
                    }
                }
            }
        }
    }
}

/// A post: what it says, each reference as the reader's inline view of it.
view post_view(p: Post) {
    rich_text(p.body)
}

/// A post in a list: its first line.
view post_row(p: Post) {
    row(p.body.excerpt)
}

/// A task in a list: its title.
view task_row(t: Task) {
    row(t.title)
}

/// A post's window with its body to type into, and what happened to it.
view post_edit(p: Post) {
    stack {
        ui.BlockEditor(bind: p.body, placeholder: "Say something")
        std.history(p)
    }
}

/// Finds each occurrence in a post's original character coordinates.
action matches_in(p: Post, words: Text) -> List<List<Int>> {
    p.body.match_ranges(words)
}
