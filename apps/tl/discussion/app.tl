app so.tilo.lang.discussion "Discussion" (icon: .messages_square, category: .office)

use tilo.workspace as workspace

/// Where it was first written, when it was moved here from another tracker or service: the
/// person there, the service, where it reads there and its reference, so a task or a thread
/// imported from elsewhere says where it came from.
type Origin {
    /// Who wrote it there, as they were named.
    author: Text
    /// The name they were known by there, when it differs.
    handle: Option<Text> = .none
    /// The service it came from.
    source: Text
    /// Where it reads there.
    url: Option<Text> = .none
    /// Its reference there, such as its number.
    reference: Option<Text> = .none
    /// When it was first written there.
    created: Option<Time> = .none
    /// When it last changed there.
    updated: Option<Time> = .none
}

/// What someone said about one resource: a task, a note, a mail, a day. A comment is made from
/// the resource it is about (`created(c)?.from`), which puts it in that resource's thread; and
/// because it is made from it, it is a change to it for whoever made or read that resource, so
/// the row of the task it is about, and the place holding it, count a new comment the way they
/// count an edit.
///
/// What the rest of a workspace makes of these resources is the page's to say: a page that draws
/// the thread under a resource draws what is about it there, and leaves it out of `std.linked`
/// (`said_about`).
type Comment {
    text: RichText
    /// The comment it answers, if it answers one: a reply stands under the remark it answers.
    reply_to: Option<Comment> = .none
    /// Whether what was asked for is done: a remark taken care of folds away, and its author or
    /// anyone reading it may open it again.
    resolved: Bool = false
    /// Whether an agent wrote it: its author is the agent, and a reader says so.
    by_agent: Bool = false
    /// Where it was first written, when it was moved here from another tracker.
    origin: Option<Origin> = .none
    /// The step of an agent's run that wrote it: the action it called, or what it did.
    step: Text = ""
    /// The resource the step looked up, when it read one.
    lookup: Text = ""
    /// Whether a later session's words folded it into the resource's note.
    incorporated: Bool = false

    search {
        filter resolved (icon: .circle_check)
        filter by_agent (icon: .bot)
    }
}

/// Every comment of the workspace, in the order they were made.
type Comments {
    items: Collection<Comment>
}

root comments: Comments

default view recently for comments

default view comment_page for Comment

row view remark for Comment

/// Says something about the resource the comment is made from: the thread under a task, a note
/// or a mail says it with `.made_from(r)`, so the comment records what it is about. An agent
/// says something the same way, its comment its own as any person's is.
action comment(
    all: Comments,
    text: RichText,
    origin: Option<Origin> = .none,
    step: Text = "",
    lookup: Text = "",
    incorporated: Bool = false,
) -> Comment (icon: .message_square, label: "Comment", did: "commented", field: comments) {
    require not text.is_empty() "Write a comment first"
    all.items.insert(
        Comment(
            text: text,
            by_agent: invoker.kind() == .agent,
            origin: origin,
            step: step,
            lookup: lookup,
            incorporated: incorporated,
        ),
    )
}

/// Changes what a comment says. Only its author may.
action edit(c: Comment, text: RichText = c.text) (icon: .pencil, label: "Edit") {
    require created(c)?.owner == invoker "Only its author can edit a comment"
    require not text.is_empty() "Write a comment first"
    c.text = text
}

/// Answers a comment: the reply stands under the remark it answers, as a conversation's answer
/// does, and what it is about is what the remark is about.
action reply(c: Comment, text: RichText) -> Comment (
    icon: .reply,
    label: "Reply",
    did: "replied",
    field: comments,
) {
    require not text.is_empty() "Write a reply first"
    comments.items.insert(Comment(text: text, reply_to: c, by_agent: invoker.kind() == .agent))
}

/// Marks a comment as taken care of, or opens it again. Whoever may read the thread may resolve
/// it: resolving says the words were dealt with, not that its author agrees.
action resolve(c: Comment, resolved: Bool = true) (
    icon: .circle_check,
    label: if resolved { "Resolve" } else { "Open again" },
) {
    c.resolved = resolved
}

/// Deletes a comment. Only its author may. The platform takes it back rather than asking first,
/// and the removal is a version of the comment, so who removed it stays answerable.
destructive action delete(all: Comments, c: Comment) (
    icon: .trash,
    label: "Delete",
    field: comments,
) {
    require created(c)?.owner == invoker "Only its author can delete a comment"
    all.items.remove(c)
}

/// What the thread under `about` draws: the comments made from it, which a page that draws the
/// thread leaves out of `std.linked` (`without`), so what is said about a resource is drawn
/// once. The query is `linked`'s, as `thread`'s is: what the index says links to `about` and is
/// one of these comments.
fn said_about(about: host.Resource) -> List<host.Resource> {
    let said = comments.items.filter(c -> created(c)?.from == about)
    linked(about).filter(l -> said.any(c -> l.of == c)).map(l -> l.of)
}

/// What people said about `about`, oldest first — each with the face of who said it, when, what
/// they said, and that they changed it — and the field to say more. A comment someone else made
/// since the person last read `about` stands under the line saying so.
///
/// It takes the resource as the host's `Resource`, any resource of the workspace, so an app
/// that has something to discuss places it in one line: a task's page and a note's view
/// `use` this app and call `thread(t)`. It reads what was said about it and nothing of what it
/// holds, so what is edited about it elsewhere leaves the thread as it stands.
view thread(about: host.Resource) {
    state draft: RichText = RichText("")
    thread_where(about, draft, comment(comments, draft).made_from(about))
}

/// The thread under `about` where the app says what sending its composer does: `send` is the
/// action the words are given to, so an app that anchors what is said to the place it is said
/// about makes the remark and the anchor in one change. The comment `open` stands marked, for
/// a person who pressed its marker in the margin and came here to read it.
view thread_where(about: host.Resource, draft: State<RichText>, send: Action, open: Text = "") {
    state editing: Option<Comment> = .none
    state revised: RichText = RichText("")
    let all = comments.items
    let said = all.filter(c -> created(c)?.from == about and c.reply_to == .none)
    let unread = said.find(c -> not unseen(c).is_empty())
    let spoke = speakers(said)
    // The field invites the first comment. Keep it mounted when a
    // collaborator starts the conversation while someone is typing.
    stack(gap: .related) {
        if not said.is_empty() {
            section("Discussion") {
                for c in said {
                    if unread == .some(c) {
                        ui.SectionDivider(tone: .accent)
                    } else if open != "" and c.id() == open {
                        ui.SectionDivider("", tone: .accent)
                    }
                    comment_thread(
                        c,
                        all.filter(r -> r.reply_to == .some(c)),
                        spoke,
                        editing,
                        revised,
                    )
                }
            }
        }
        std.composer(draft, "Add a comment", send, speakers: spoke)
    }
}

/// A comment with what answers it, and the field a person answers it in: its replies stand
/// under it, a step in, each as a comment's own row. A comment taken care of says so on its
/// control, which opens it again.
template view comment_thread(
    c: Comment,
    replies: List<Comment>,
    spoke: List<Actor>,
    editing: State<Option<Comment>>,
    revised: State<RichText>,
) {
    state answering: Bool = false
    state answer: RichText = RichText("")
    stack(gap: .tight) {
        comment_row(c, spoke, editing, revised)
        if not replies.is_empty() {
            stack(gap: .tight, padding: .related) {
                for r in replies {
                    comment_row(r, spoke, editing, revised)
                }
            }
        }
        row(gap: .tight) {
            ui.Button(
                if answering { "Cancel" } else { "Reply" },
                icon: .reply,
                role: .plain,
                size: .small,
            ) {
                on press: if answering {
                    set(answering, false).then(set(answer, RichText("")))
                } else { set(answering, true) }
            }
            ui.Button(
                if c.resolved { "Open again" } else { "Resolve" },
                icon: .circle_check,
                role: .plain,
                size: .small,
                toggled: c.resolved,
            ) {
                on press: resolve(c, not c.resolved)
            }
        }
        if answering {
            std.composer(
                answer,
                "Write a reply",
                reply(c, answer).then(set(answering, false)),
                speakers: spoke,
            )
        }
    }
}

/// One comment of a thread: who said it and when over what they said — in an editor while its
/// author changes it — and what they can do to it while they are over it. What it says stands
/// at the name's left edge, not the face's, as a conversation's lines and a history's steps do.
/// `spoke` is who the thread's `@` drawer offers, its own people first.
view comment_row(
    c: Comment,
    spoke: List<Actor>,
    editing: State<Option<Comment>>,
    revised: State<RichText>,
) {
    let made = created(c)
    row(gap: .tight, align: .start) {
        avatar(made?.who)
        // What the comment holds, under the line naming who said it: the face stands beside the
        // whole of it rather than over it.
        stack(gap: .tight, fill: 1.0) {
            row(gap: .tight, align: .center) {
                if let who = made?.who {
                    text(who.name() ?? phrase("tilolang-unnamed-member"), role: .label)
                }
                if c.by_agent {
                    ui.Badge("Agent", tone: .info)
                }
                if c.resolved {
                    ui.Badge("Resolved", tone: .success)
                }
                if let at = made?.at {
                    ui.Time(at, role: .caption, secondary: true)
                }
            }
            if editing == c {
                rich_input(bind: revised, placeholder: "Edit comment", speakers: spoke) {
                    on submit: edit(c, revised).then(set(editing, .none))
                }
                row {
                    ui.Button("Cancel") {
                        on press: set(editing, .none)
                    }
                    ui.Button("Save", icon: .check, role: .primary) {
                        on press: edit(c, revised).then(set(editing, .none))
                    }
                }
            } else {
                written(c)
            }
            if made?.who == invoker {
                ui.HoverToolbar {
                    ui.Button("Edit", icon: .pencil, icon_only: true) {
                        on press: set(revised, c.text).then(set(editing, c))
                    }
                    button(delete(comments, c))
                }
            }
        }
    }
}

/// What a comment says, and that it was edited when its history holds an edit. References in it
/// draw as what they name.
view written(c: Comment) {
    rich_text(c.text)
    if history(c).any(v -> v.is(edit)) {
        text("edited", role: .caption, secondary: true)
    }
}

/// Everything said lately, each remark under the resource it is about, the one chosen opening
/// beside them as the thread it stands in: the window of the app itself, where a thread is found
/// by what it is about and opens it.
view recently(all: Comments) {
    std.browse(
        all,
        all.items,
        places: [Comment.resolved, Comment.by_agent],
        everything: "All comments",
        empty: "Nothing said yet",
        opens: false,
    ) { c ->
        remark(c)
    }
}

/// A comment's window: where it was said, which opens, and the thread it stands in — the same
/// thread that stands under what it is about. A standalone comment still renders its full thread,
/// replies, and actions (reply, resolve, edit, delete).
view comment_page(c: Comment) {
    state editing: Option<Comment> = .none
    state revised: RichText = RichText("")
    let about = created(c)?.from
    let root_comment = if let parent = c.reply_to { parent } else { c }
    let replies = comments.items.filter(r -> r.reply_to == .some(root_comment))
    let spoke = speakers([root_comment])
    std.document(c) {
        std.origin(c)
        if let at = about {
            thread(at)
        } else {
            comment_thread(root_comment, replies, spoke, editing, revised)
        }
    }
}

/// One comment as a row: what was said, under the resource or thread it answers.
view remark(c: Comment) {
    let context = if let about = created(c)?.from {
        meta(about).title
    } else if let parent = c.reply_to {
        meta(parent).title
    } else if c.resolved { std.say("Resolved") } else { "" }
    ui.ListRow(
        meta(c).title,
        secondary: context,
        icon: if c.resolved { .circle_check } else if c.by_agent { .bot } else { .message_square },
    )
}
