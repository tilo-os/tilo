app so.tilo.assistant "Assistant" (
    icon: .sparkles,
    category: .office,
    tagline: "Ask your workspace's assistant to get things done",
    keywords: ["assistant", "ai", "ai assistant", "agent", "my agent", "llm", "copilot", "chatbot", "ask", "help", "assistent", "ki", "künstliche intelligenz", "kuenstliche intelligenz", "helfer", "fragen"],
    splash_budget: 250,
)

use tilo.workspace as workspace
use tilo.models as models
use so.tilo.chat as chat
use so.tilo.tasks as tasks
use so.tilo.session as session
use so.tilo.device as device
use so.tilo.history as history

/// The workspace assistant. Each assignment is a task with its own progress and
/// discussion. Quick questions use the existing direct conversation.
type Assistant {
}

root assistant: Assistant

default view window for Assistant

/// Writes `body` to the workspace's assistant, in the direct conversation with it.
///
/// The first message opens that conversation; the assistant answers nothing, so the window stays
/// on it. The person invoking it is who writes, so the message names them, and no caller names
/// anyone.
action ask(a: Assistant, body: RichText, reply_to: Option<chat.Message> = .none) (
    icon: .send,
    label: "Ask the assistant",
) {
    require not body.is_empty() "Type a message first"
    require chat.assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require chat.assistant_member(workspace.agents) != .none "Your assistant is unavailable"
    if let member = chat.assistant_member(workspace.agents) {
        chat.write_to(chat.conversations, member, body, reply_to: reply_to)
    }
}

/// Starts a separate chat in the assistant's direct conversation with the invoker.
action new_chat(a: Assistant, title: Text = std.say("New chat")) -> chat.Thread (
    icon: .square_pen,
    label: "New chat",
) {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    let who = main_assistant_member() ?? invoker.principal()
    chat.new_direct_thread(chat.conversations, who, name: title)
}

action ask_in_thread(
    a: Assistant,
    thread: chat.Thread,
    body: RichText,
    reply_to: Option<chat.Message> = .none,
    from_draft: Bool = false,
) (icon: .send, label: "Ask in chat") {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    if from_draft {
        let draft = chat.draft_for(chat.conversations, thread, invoker)
        chat.send(thread, body, reply_to: reply_to, draft: draft)
    } else {
        chat.send_with_files(chat.conversations, thread, body, reply_to: reply_to)
    }
}

action rename_chat(a: Assistant, thread: chat.Thread, name: Text) (
    icon: .pencil,
    label: "Rename chat",
) {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    require name.trim() != "" "Name the chat first"
    chat.rename_thread(thread, name)
}

action archive_chat(a: Assistant, thread: chat.Thread, archived: Bool = true) (
    icon: .archive,
    label: "Archive chat",
) {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    chat.archive_thread(thread, archived: archived)
}

/// Permanently deletes an assistant chat thread.
destructive action delete_chat(a: Assistant, thread: chat.Thread) (
    icon: .trash_2,
    label: "Delete chat",
) {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    let who = main_assistant_member() ?? invoker.principal()
    let d = chat.message_person(chat.conversations, who)
    chat.delete_thread(d, thread)
}

/// Forks the current assistant chat (or branches from a specific message) into a new thread.
action fork_chat(
    a: Assistant,
    thread: Option<chat.Thread> = .none,
    up_to: Option<chat.Message> = .none,
    name: Text = "",
) -> chat.Thread (icon: .git_branch, label: "Fork chat") {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require match thread {
        .some(t) => is_own_assistant_thread(invoker.principal(), t),
        .none => true,
    } "That chat doesn't belong to your assistant conversation"
    let who = main_assistant_member() ?? invoker.principal()
    let d = chat.message_person(chat.conversations, who)
    if let t = thread {
        chat.fork_thread(d, t, up_to: up_to, name: name)
    } else {
        chat.fork_thread(d, d, up_to: up_to, name: name)
    }
}

/// Writes `body` to a sub-agent identified by `agent_id`, in that sub-agent's own direct
/// conversation.
action ask_sub_agent(a: Assistant, agent_id: Text, body: RichText) (
    icon: .send,
    label: "Message sub-agent",
) {
    require agent_id.trim() != "" "Choose a sub-agent first"
    require not body.is_empty() "Type a message first"
    require workspace.agents.agents.any(x -> x.id == agent_id) "That sub-agent could not be found"
    if let ag = workspace.agents.agents.find(x -> x.id == agent_id) {
        if let member = chat.agent_member(ag) {
            chat.write_to(chat.conversations, member, body)
        }
    }
}

/// Asks the workspace's assistant to start a sub-agent for `job`.
agents action start_sub_agent(a: Assistant, job: Text) (icon: .plus, label: "Start a sub-agent") {
    require job.trim() != "" "Say what the job is first"
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require chat.assistant(workspace.agents) != .none "Resume your assistant before starting a sub-agent"
    if let ag = chat.assistant(workspace.agents) {
        let _ = chat.ask_for_sub_agent(chat.conversations, agent: ag, job: job)
    }
}

/// Stops a running sub-agent identified by `agent_id`.
action stop_sub_agent(a: Assistant, agent_id: Text) (icon: .square, label: "Stop sub-agent") {
    require agent_id.trim() != "" "Choose a sub-agent first"
    require workspace.agents.agents.any(x -> x.id == agent_id) "That sub-agent could not be found"
    workspace.stop_sub_agent(workspace.agents, agent: agent_id)
}

/// Pauses or resumes the workspace's main assistant.
action toggle_pause_assistant(a: Assistant) (icon: .pause, label: "Pause or resume assistant") {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    if let ag = main_assistant(workspace.agents) {
        if ag.state == .paused {
            workspace.resume_agent(workspace.agents, agent: ag.id)
        } else {
            workspace.pause_agent(workspace.agents, agent: ag.id)
        }
    }
}

/// Updates the workspace assistant's standing instructions.
action update_instruction(a: Assistant, instruction: Text) (
    icon: .pencil,
    label: "Update instructions",
) {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    if let ag = main_assistant(workspace.agents) {
        let trimmed = instruction.trim()
        workspace.set_agent_instruction(
            workspace.agents,
            agent: ag.id,
            instruction: if trimmed == "" { .none } else { .some(trimmed) },
        )
    }
}

/// Makes the workspace's assistant, through the workspace's own record of its agents, as Chat's
/// own step does: what went wrong is said in the window until a try works.
action make_assistant(a: Assistant) -> Text (icon: .bot, label: "Set up the assistant") {
    match try workspace.create_agent(workspace.agents, name: "Assistant") {
        .ok => "",
        .err(trouble) => trouble,
    }
}

/// Opens the settings where the workspace's model providers and keys are kept.
action open_model_settings(a: Assistant) (icon: .settings, label: "Open the model settings") {
    session.open_settings(link: "settings://agent_models")
}

/// Opens the workspace permissions and capability grants in Settings.
action open_permissions_settings(a: Assistant) (
    icon: .shield,
    label: "Open workspace permissions",
) {
    session.open_settings(link: "settings://permissions")
}

/// Only the host knows whether this computer can use a provider without a key.
fn offers_models(p: models.ProviderView) -> Bool {
    p.enabled and (p.configured or p.keyless_local and not p.models.is_empty())
}

fn needs_key(p: models.ProviderView) -> Bool {
    not p.signs_in and not p.configured and not p.keyless_local
}

/// Whether the workspace offers its agents a provider to answer with.
fn has_model(p: models.ModelProviders) -> Bool {
    p.providers.any(x -> offers_models(x))
}

/// The workspace's main assistant, whether active or paused (never retired).
fn main_assistant(roster: workspace.WorkspaceAgent) -> Option<workspace.Agent> {
    if let active = chat.assistant(roster) {
        return .some(active)
    }
    roster.agents
        .filter(a -> a.sub == .none)
        .filter(a -> a.mcp_client == .none)
        .filter(a -> a.state == .paused)
        .sort_by(a -> a.created_at)
        .first()
}

fn main_assistant_member() -> Option<Actor> {
    if let ag = main_assistant(workspace.agents) { chat.agent_member(ag) } else { .none }
}

/// Recursive helper for [`descends_from`], bounded to `remaining` hops so cyclic graphs never loop.
fn descends_from_depth(
    agents: List<workspace.Agent>,
    root_id: Text,
    candidate: workspace.Agent,
    remaining: Int,
) -> Bool {
    if remaining <= 0 {
        return false
    }
    let parent_id = match candidate.sub {
        .none => "",
        .some(s) => s.started_by,
    }
    if parent_id == "" {
        return false
    }
    if parent_id == root_id {
        return true
    }
    if let parent = agents.find(x -> x.id == parent_id) {
        descends_from_depth(agents, root_id, parent, remaining - 1)
    } else { false }
}

/// Whether `candidate` descends from `root_id` through `sub.started_by` (up to 8 levels deep).
fn descends_from(agents: List<workspace.Agent>, root_id: Text, candidate: workspace.Agent) -> Bool {
    descends_from_depth(agents, root_id, candidate, 8)
}

/// History and the active sidebar share the same authorized subtree.
fn all_subs_of(roster: workspace.WorkspaceAgent, root: workspace.Agent) -> List<workspace.Agent> {
    roster.agents.filter(a -> descends_from(roster.agents, root.id, a))
}

/// Only walk parents for the few jobs shown beside the conversation. A
/// finished parent still anchors its running children and links back to them.
fn sub_branch(
    subs: List<workspace.Agent>,
    child: workspace.Agent,
    remaining: Int,
) -> List<workspace.Agent> {
    if remaining > 1 {
        if let parent = subs.find(p -> child.sub?.started_by == .some(p.id)) {
            return sub_branch(subs, parent, remaining - 1) + [child]
        }
    }
    [child]
}

/// Leave the full history in Sub-agents. Keep the open thread reachable
/// even if it finishes while someone is reading it.
fn chat_jobs(
    subs: List<workspace.Agent>,
    live: List<workspace.Agent>,
    opened: Option<workspace.Agent>,
) -> List<workspace.Agent> {
    let shown: List<workspace.Agent> = []
    let picked = if let current = opened { [current] } else { [] }
    for job in live.take(4) + picked {
        for entry in sub_branch(subs, job, 8) {
            if not shown.any(row -> row.id == entry.id) {
                shown = shown + [entry]
            }
        }
    }
    // A result still belongs beside the running job that asked for it. Use only
    // spare rows, so no finished child displaces work waiting for the person.
    if shown.len() < 4 and not live.is_empty() {
        let recent = subs
            .filter(
                child -> not is_sub_active(child)
                    and live.any(parent -> child.sub?.started_by == .some(parent.id))
                    and not shown.any(row -> row.id == child.id),
            )
            .sort_by(child -> child.sub?.since ?? child.created_at, desc)
            .take(4 - shown.len())
        shown = shown + recent
    }
    shown
}

/// Surface pending decisions before running work and history. Keep
/// recent updates first within each group.
fn work_order(subs: List<workspace.Agent>) -> List<workspace.Agent> {
    subs
        .sort_by(s -> s.sub?.since ?? s.created_at, desc)
        .sort_by(
            s -> if s.sub?.stands == .some(.needs_person) {
                0
            } else if s.sub?.stands == .some(.working) { 1 } else { 2 },
        )
}

/// The direct conversation of the person looking with the assistant `who`, none before the first
/// message.
fn conversation_with(me: Actor, who: Actor) -> Option<chat.Direct> {
    chat.direct_of(chat.conversations, chat.people_of(me, who))
}

/// Whether `thread` belongs to `me`'s direct conversation with the live authorized main
/// assistant.
fn is_own_assistant_thread(me: Actor, thread: chat.Thread) -> Bool {
    match main_assistant_member() {
        .none => false,
        .some(who) => match conversation_with(me, who) {
            .none => false,
            .some(d) => d.threads.any(t -> t == thread),
        },
    }
}

/// Keep the two setup destinations beside the first question. The shell
/// groups the other published commands under Other actions.
template view setup_window(
    a: Assistant,
    draft: State<RichText>,
    p: models.ModelProviders,
    guide: State<Bool>,
) {
    ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
        menu: {
            ui.ContextMenu {
                ui.MenuItem("Models & API keys", icon: .key) {
                    on choose: open_model_settings(a)
                }
                ui.MenuItem("Workspace permissions", icon: .shield) {
                    on choose: open_permissions_settings(a)
                }
            }
        }
        content: {
            making(a, draft, p, guide)
        }
    }
}

/// The window: setting up a model while the workspace has none, making the assistant while it has
/// none, and the full Assistant workspace (main chat, sub-agents, skills, and supervision) once
/// it has.
view window(a: Assistant) {
    // Keep the draft in this window while the provider and agent become ready.
    state guide: Bool = false
    state main_draft: RichText = RichText("")
    state place: Text = "/chat"
    state selected_skill: Option<chat.Skill> = .none
    state renaming_thread: Option<chat.Thread> = .none
    // Setup belongs to the main chat. Threads keep their own drafts in Chat.
    // Reopening the guide must leave a question in progress alone.
    on show setup_help "Help me set up Tilo" (icon: .list_checks): if main_draft.is_empty() {
        set(place, "/chat").then(set(guide, true)).then(set(main_draft, RichText(setup_question())))
    } else {
        set(place, "/chat").then(set(guide, true))
    }
    on show work "Assigned work": set(place, "/work")
    on show main_chat "Main chat": set(place, "/chat")
    on show sub_agents "Sub-agents": set(place, "/sub-agents")
    on show start_sub_agent "Start a sub-agent": set(place, "/start-sub-agent")
    on show skills "Skills": set(place, "/skills")
    on show supervision "Supervision": set(place, "/supervision")
    on show models_and_keys "Models & keys": set(place, "/models")
    on show(s: chat.Skill): set(selected_skill, s).then(set(place, "/skills"))
    on show(t: chat.Thread): set(renaming_thread, .none).then(set(place, "/thread/{t.id()}"))
    let p = models.models
    if let why = unreadable(p) {
        setup_fallback(guide) {
            ui.EmptyState(
                "Couldn’t load models",
                icon: .triangle_alert,
                message: why,
                error: true,
                action: "Models & API keys",
            ) {
                on act: open_model_settings(a)
            }
        }
    } else if not has_model(p) {
        setup_window(a, main_draft, p, guide)
    } else if let why = unreadable(workspace.agents) {
        setup_fallback(guide) {
            ui.EmptyState(
                "The workspace's agents could not be read",
                message: why,
                icon: .triangle_alert,
                error: true,
            )
        }
    } else {
        match main_assistant(workspace.agents) {
            .none => setup_window(a, main_draft, p, guide),
            .some(ag) => match chat.agent_member(ag) {
                .none => ui.NavShell(
                    content_kind: .page,
                    title: std.say("Assistant"),
                ) {
                    content: {
                        setup_fallback(guide) {
                            if let why = unreadable(workspace.members) {
                                ui.EmptyState(
                                    "Couldn’t load workspace members",
                                    message: why,
                                    icon: .triangle_alert,
                                    error: true,
                                )
                            } else {
                                ui.EmptyState(
                                    "{ag.name} is unavailable",
                                    icon: .bot,
                                )
                            }
                        }
                    }
                },
                .some(who) => workspace_view(
                    a,
                    ag,
                    who,
                    main_draft,
                    guide,
                    place,
                    selected_skill,
                    renaming_thread,
                ),
            },
        }
    }
}

fn first_assignment(who: Actor) -> Bool {
    not tasks.tasks.items.any(t -> t.assignee == .some(who))
}

/// A task starts its own agent turn. Reuse Tasks' entry and live list so that an
/// assignment made elsewhere and one made here have the same controls and history.
view assigned_work(a: Assistant, ag: workspace.Agent, who: Actor) {
    on show(t: tasks.Task): open(t, view: tasks.task_page)
    ui.Docked(fill: 1.0) {
        foot: {
            if unreadable(tasks.tasks) == .none {
                stack {
                    if ag.state == .paused {
                        row(gap: .related, align: .center, padding: .tight) {
                            ui.Badge("Paused", tone: .warning)
                            ui.Text(
                                "{ag.name} is paused",
                                role: .caption,
                                secondary: true,
                                fill: 1.0,
                            )
                            ui.Button("Resume", icon: .play, size: .small, role: .primary) {
                                on press: toggle_pause_assistant(a)
                            }
                        }
                    } else {
                        std.add_entry(
                            "Give {ag.name} a task",
                            tasks.new_task(tasks.tasks, assignee: .some(who)),
                        )
                    }
                }
            }
        }
        std.readable(of: tasks.tasks, message: "Assigned tasks could not be read") {
            let assigned = tasks.tasks.items.filter(
                t -> t.assignee == .some(who) and not tasks.closed(t.status),
            )
            if ag.state != .paused and first_assignment(who) {
                let title = std.say("Draft a Tilo setup checklist")
                ui.Scroll(fill_height: true) {
                    ui.EmptyState(
                        title,
                        icon: .list_checks,
                        message: setup_question(),
                        action: "Assign checklist in this workspace",
                    ) {
                        on act: tasks.new_task(
                            tasks.tasks,
                            assignee: .some(who),
                            title: title,
                            notes: RichText(setup_question()),
                        )
                    }
                }
            } else if assigned.is_empty() {
                ui.Scroll(fill_height: true) {
                    ui.EmptyState(
                        "No open tasks",
                        icon: .list_checks,
                        message: "Assign a task below and {ag.name} will pick it up and track progress here.",
                    )
                }
            } else {
                ui.VirtualList {
                    for t in assigned {
                        ui.ListItem(item: t) {
                            tasks.task_row(t, .none, false, t.parent, false, false)
                        }
                    }
                }
            }
        }
    }
}

/// The ready Assistant workspace: sidebar for the main conversation, sub-agents, skills and
/// supervision, with the active pane beside it.
view workspace_view(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    main_draft: State<RichText>,
    guide: State<Bool>,
    place: State<Text>,
    selected_skill: State<Option<chat.Skill>>,
    renaming_thread: State<Option<chat.Thread>>,
) {
    state rename_draft: Text = ""
    state show_archived: Bool = false
    state inspector_open: Bool = false
    state quick_task: Text = ""
    let subs = all_subs_of(workspace.agents, ag)
    let live_jobs = work_order(subs.filter(s -> is_sub_active(s)))
    let skill_count = chat.conversations.skills.count()
    let open_tasks = tasks.tasks.items
        .filter(t -> t.assignee == .some(who) and not tasks.closed(t.status))
        .count()
    let direct = conversation_with(invoker.principal(), who)
    // Keep the same destination before and after the first message.
    // Conversation text stays out of navigation.
    let main_title = std.say("Main chat")
    let all_threads: List<chat.Thread> = if let d = direct { d.threads } else { [] }
    let threads: List<chat.Thread> = all_threads
        .filter(t -> not t.archived)
        .sort_by(t -> thread_recency_key(t), desc)
    let archived_threads: List<chat.Thread> = all_threads
        .filter(t -> t.archived)
        .sort_by(t -> thread_recency_key(t), desc)
    let thread = threads.find(t -> place == "/thread/{t.id()}")
    let archived_thread = archived_threads.find(t -> place == "/archived/{t.id()}")
    let active_sub = if place.starts_with("/sub/") {
        subs.find(s -> "/sub/{s.id}" == place)
    } else { .none }
    let in_chat = place == "/chat" or thread != .none or archived_thread != .none
    ui.NavShell(
        content_kind: .document,
        title: if place == "/work" {
            std.say("Assigned work")
        } else if place == "/sub-agents" {
            std.say("Sub-agents")
        } else if place == "/start-sub-agent" {
            std.say("Start a sub-agent")
        } else if place == "/skills" {
            std.say("Skills")
        } else if place == "/supervision" {
            std.say("Supervision")
        } else if place == "/models" {
            std.say("Models & keys")
        } else if let sub_ag = active_sub {
            match sub_ag.sub {
                .some(sub) => sub.job,
                .none => sub_ag.name,
            }
        } else if let t = thread {
            t.name
        } else if let t = archived_thread { t.name } else { main_title },
        sidebar_title: std.say("Assistant"),
        inspector_open: inspector_open,
    ) {
        actions: {
            // People always enter a job in the task editor. Agents and
            // scripts supply it directly to start_sub_agent.
            ui.Button(
                std.say("Start a sub-agent"),
                icon: .plus,
                key: "Ctrl+Shift+N",
                in_menu: true,
            ) {
                on press: set(renaming_thread, .none).then(set(place, "/start-sub-agent"))
            }
            if in_chat {
                ui.Button(
                    "New chat",
                    icon: .square_pen,
                    icon_only: true,
                    role: .plain,
                    key: "Ctrl+N",
                ) {
                    on press: {
                        let created = chat.new_direct_thread(chat.conversations, who)
                        set(renaming_thread, .none).then(set(place, "/thread/{created.id()}"))
                    }
                }
                if let t = thread {
                    ui.MenuButton("Chat actions", icon: .message_circle, icon_only: true) {
                        ui.MenuItem(std.say("Rename chat"), icon: .pencil) {
                            on choose: set(rename_draft, t.name)
                                .then(
                                    set(renaming_thread, .some(t)),
                                )
                        }
                        if let d = direct {
                            ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                on choose: {
                                    let created = fork_chat(a, thread: .some(t))
                                    let path = "/thread/{created.id()}"
                                    chat
                                        .prepare_thread_draft(
                                            chat.conversations,
                                            created,
                                        )
                                        .then(
                                            set(renaming_thread, .none),
                                        )
                                        .then(
                                            set(place, path),
                                        )
                                }
                            }
                        }
                        if not t.messages.is_empty() {
                            ui.MenuItem(std.say("Export markdown"), icon: .download) {
                                on choose: chat.export_markdown(t)
                            }
                        }
                        ui.MenuSeparator()
                        ui.MenuItem(std.say("Archive chat"), icon: .archive) {
                            on choose: chat
                                .archive_thread(t, archived: true)
                                .then(set(place, "/chat"))
                        }
                        if let d = direct {
                            ui.MenuItem(std.say("Delete chat"), icon: .trash_2, destructive: true) {
                                on choose: chat
                                    .delete_thread(d, t)
                                    .then(
                                        set(renaming_thread, .none),
                                    )
                                    .then(set(place, "/chat"))
                            }
                        }
                    }
                } else if let t = archived_thread {
                    ui.MenuButton("Chat actions", icon: .message_circle, icon_only: true) {
                        ui.MenuItem(std.say("Restore chat"), icon: .rotate_ccw) {
                            on choose: chat
                                .archive_thread(t, archived: false)
                                .then(
                                    chat.prepare_thread_draft(chat.conversations, t),
                                )
                                .then(set(show_archived, false))
                                .then(
                                    set(place, "/thread/{t.id()}"),
                                )
                        }
                        if let d = direct {
                            ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                on choose: {
                                    let created = fork_chat(a, thread: .some(t))
                                    let path = "/thread/{created.id()}"
                                    chat
                                        .prepare_thread_draft(
                                            chat.conversations,
                                            created,
                                        )
                                        .then(
                                            set(renaming_thread, .none),
                                        )
                                        .then(
                                            set(place, path),
                                        )
                                }
                            }
                            ui.MenuSeparator()
                            ui.MenuItem(std.say("Delete chat"), icon: .trash_2, destructive: true) {
                                on choose: chat.delete_thread(d, t).then(set(place, "/chat"))
                            }
                        }
                    }
                } else if let d = direct {
                    if not d.messages.is_empty() {
                        ui.MenuButton("Chat actions", icon: .message_circle, icon_only: true) {
                            ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                on choose: {
                                    let created = fork_chat(a)
                                    let path = "/thread/{created.id()}"
                                    chat
                                        .prepare_thread_draft(
                                            chat.conversations,
                                            created,
                                        )
                                        .then(
                                            set(renaming_thread, .none),
                                        )
                                        .then(
                                            set(place, path),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Export markdown"), icon: .download) {
                                on choose: chat.export_markdown(d)
                            }
                        }
                    }
                }
            }
            ui.Button(
                if inspector_open {
                    std.say("Hide workspace panel")
                } else { std.say("Show workspace panel") },
                icon: .panel_right,
                icon_only: true,
                role: .plain,
            ) {
                on press: set(inspector_open, not inspector_open)
            }
        }
        sidebar: {
            ui.Docked(fill: 1.0) {
                foot: {
                    ui.NavList(selected: place) {
                        ui.NavSection(std.say("Manage"), collapsible: true) {
                            ui.NavItem(
                                "/sub-agents",
                                std.say("Sub-agents"),
                                icon: .users,
                                count: live_jobs.len(),
                            ) {
                                on select: set(renaming_thread, .none)
                                    .then(
                                        set(place, "/sub-agents"),
                                    )
                            }
                            ui.NavItem("/models", std.say("Models & keys"), icon: .key) {
                                on select: set(place, "/models")
                            }
                            ui.NavItem(
                                "/skills",
                                std.say("Skills"),
                                icon: .book_open,
                                count: skill_count,
                            ) {
                                on select: set(place, "/skills").then(set(selected_skill, .none))
                            }
                            ui.NavItem(
                                "/supervision",
                                std.say("Supervision"),
                                icon: .shield,
                                secondary: if ag.state == .paused {
                                    std.say("Paused")
                                } else { "" },
                            ) {
                                on select: set(place, "/supervision")
                            }
                        }
                    }
                }
                ui.NavList(
                    selected: if place.starts_with("/thread/") and thread == .none
                        or place.starts_with("/archived/") and archived_thread == .none {
                        "/chat"
                    } else { place },
                ) {
                    ui.NavItem("/new-chat", std.say("New chat"), icon: .square_pen) {
                        on select: {
                            let created = chat.new_direct_thread(chat.conversations, who)
                            set(renaming_thread, .none).then(set(place, "/thread/{created.id()}"))
                        }
                    }
                    ui.NavItem(
                        "/work",
                        std.say("Assigned work"),
                        icon: .list_checks,
                        count: open_tasks,
                    ) {
                        on select: set(place, "/work")
                    }
                    ui.NavSection(std.say("Chats"), collapsible: true) {
                        ui.NavItem(
                            "/chat",
                            main_title,
                            icon: .sparkles,
                            secondary: if ag.state == .paused { std.say("Paused") } else { "" },
                        ) {
                            on select: set(renaming_thread, .none).then(set(place, "/chat"))
                            menu: {
                                ui.MenuItem(std.say("New chat"), icon: .square_pen) {
                                    on choose: {
                                        let created = chat.new_direct_thread(
                                            chat.conversations,
                                            who,
                                        )
                                        set(renaming_thread, .none)
                                            .then(
                                                set(place, "/thread/{created.id()}"),
                                            )
                                    }
                                }
                                if let d = direct {
                                    if not d.messages.is_empty() {
                                        ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                            on choose: {
                                                let created = fork_chat(a)
                                                let path = "/thread/{created.id()}"
                                                chat
                                                    .prepare_thread_draft(
                                                        chat.conversations,
                                                        created,
                                                    )
                                                    .then(
                                                        set(renaming_thread, .none),
                                                    )
                                                    .then(
                                                        set(place, path),
                                                    )
                                            }
                                        }
                                        ui.MenuItem(std.say("Export markdown"), icon: .download) {
                                            on choose: chat.export_markdown(d)
                                        }
                                    }
                                }
                            }
                        }
                        for s in chat_jobs(subs, live_jobs, active_sub) {
                            if let sub = s.sub {
                                let key = "/sub/{s.id}"
                                let parent_key = if sub.started_by == ag.id {
                                    "/chat"
                                } else { "/sub/{sub.started_by}" }
                                ui.NavItem(
                                    key,
                                    sub.job,
                                    icon: if sub.stands == .needs_person {
                                        .hand
                                    } else if sub.stands == .failed {
                                        .triangle_alert
                                    } else if sub.stands == .stopped {
                                        .square
                                    } else if sub.stands == .done { .circle_check } else { .bot },
                                    secondary: chat.standing(sub),
                                    parent: parent_key,
                                ) {
                                    on select: chat
                                        .prepare_agent_draft(
                                            chat.conversations,
                                            s.id,
                                        )
                                        .then(
                                            set(renaming_thread, .none),
                                        )
                                        .then(
                                            set(place, key),
                                        )
                                    menu: {
                                        if sub.stands == .working or sub.stands == .needs_person {
                                            ui.MenuItem(
                                                std.say("Stop sub-agent"),
                                                icon: .square,
                                                destructive: true,
                                            ) {
                                                on choose: workspace.stop_sub_agent(
                                                    workspace.agents,
                                                    agent: s.id,
                                                )
                                            }
                                        }
                                        ui.MenuItem(std.say("All sub-agents"), icon: .users) {
                                            on choose: set(place, "/sub-agents")
                                        }
                                    }
                                }
                            }
                        }
                        for t in threads {
                            let path = "/thread/{t.id()}"
                            let t_working = active_turn(t.messages) != .none
                            ui.NavItem(
                                path,
                                t.name,
                                icon: .message_circle,
                                item: t,
                                secondary: if t_working { std.say("Working…") } else { "" },
                            ) {
                                on select: chat
                                    .prepare_thread_draft(
                                        chat.conversations,
                                        t,
                                    )
                                    .then(
                                        set(renaming_thread, .none),
                                    )
                                    .then(set(place, path))
                                menu: {
                                    ui.MenuItem(std.say("Rename chat"), icon: .pencil) {
                                        on choose: chat
                                            .prepare_thread_draft(
                                                chat.conversations,
                                                t,
                                            )
                                            .then(
                                                set(rename_draft, t.name),
                                            )
                                            .then(
                                                set(renaming_thread, .some(t)),
                                            )
                                            .then(
                                                set(place, path),
                                            )
                                    }
                                    if let d = direct {
                                        ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                            on choose: {
                                                let created = fork_chat(a, thread: .some(t))
                                                let path = "/thread/{created.id()}"
                                                chat
                                                    .prepare_thread_draft(
                                                        chat.conversations,
                                                        created,
                                                    )
                                                    .then(
                                                        set(renaming_thread, .none),
                                                    )
                                                    .then(
                                                        set(place, path),
                                                    )
                                            }
                                        }
                                    }
                                    if not t.messages.is_empty() {
                                        ui.MenuItem(std.say("Export markdown"), icon: .download) {
                                            on choose: chat.export_markdown(t)
                                        }
                                    }
                                    ui.MenuSeparator()
                                    ui.MenuItem(std.say("Archive chat"), icon: .archive) {
                                        on choose: chat
                                            .archive_thread(
                                                t,
                                                archived: true,
                                            )
                                            .then(
                                                set(renaming_thread, .none),
                                            )
                                            .then(
                                                set(
                                                    place,
                                                    if place == path { "/chat" } else { place },
                                                ),
                                            )
                                    }
                                    if let d = direct {
                                        ui.MenuItem(
                                            std.say("Delete chat"),
                                            icon: .trash_2,
                                            destructive: true,
                                        ) {
                                            on choose: chat
                                                .delete_thread(
                                                    d,
                                                    t,
                                                )
                                                .then(
                                                    set(renaming_thread, .none),
                                                )
                                                .then(
                                                    set(
                                                        place,
                                                        if place == path {
                                                            "/chat"
                                                        } else { place },
                                                    ),
                                                )
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if not archived_threads.is_empty() {
                        ui.NavItem(
                            "/toggle-archived",
                            if show_archived {
                                std.say("Hide archived")
                            } else {
                                std.say("Archived ({archived_threads.count()})")
                            },
                            icon: .archive,
                        ) {
                            on select: set(show_archived, not show_archived)
                        }
                        if show_archived {
                            for t in archived_threads {
                                let path = "/archived/{t.id()}"
                                ui.NavItem(path, t.name, icon: .archive, item: t) {
                                    on select: set(renaming_thread, .none).then(set(place, path))
                                    menu: {
                                        ui.MenuItem(std.say("Restore chat"), icon: .rotate_ccw) {
                                            on choose: chat
                                                .archive_thread(
                                                    t,
                                                    archived: false,
                                                )
                                                .then(
                                                    chat.prepare_thread_draft(
                                                        chat.conversations,
                                                        t,
                                                    ),
                                                )
                                                .then(
                                                    set(show_archived, false),
                                                )
                                                .then(
                                                    set(place, "/thread/{t.id()}"),
                                                )
                                        }
                                        if let d = direct {
                                            ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                                on choose: {
                                                    let created = fork_chat(a, thread: .some(t))
                                                    let path = "/thread/{created.id()}"
                                                    chat
                                                        .prepare_thread_draft(
                                                            chat.conversations,
                                                            created,
                                                        )
                                                        .then(
                                                            set(renaming_thread, .none),
                                                        )
                                                        .then(
                                                            set(place, path),
                                                        )
                                                }
                                            }
                                            ui.MenuSeparator()
                                            ui.MenuItem(
                                                std.say("Delete chat"),
                                                icon: .trash_2,
                                                destructive: true,
                                            ) {
                                                on choose: chat
                                                    .delete_thread(
                                                        d,
                                                        t,
                                                    )
                                                    .then(
                                                        set(renaming_thread, .none),
                                                    )
                                                    .then(
                                                        set(
                                                            place,
                                                            if place == path {
                                                                "/chat"
                                                            } else { place },
                                                        ),
                                                    )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        content: {
            if place == "/work" {
                assigned_work(a, ag, who)
            } else if place == "/sub-agents" {
                sub_agents_panel(a, ag, subs, place)
            } else if place == "/start-sub-agent" {
                start_sub_agent_pane(a, ag, place)
            } else if place == "/skills" {
                skills_panel(selected_skill)
            } else if place == "/supervision" {
                supervision_pane(a, ag, subs, place)
            } else if place == "/models" {
                model_management(a, models.models)
            } else if place.starts_with("/sub/") {
                let sub_id = place.replace("/sub/", "")
                match subs.find(s -> s.id == sub_id) {
                    .some(sub_ag) => sub_agent_pane(a, ag, sub_ag, subs, place),
                    .none => conversation(
                        a,
                        ag,
                        who,
                        direct,
                        .none,
                        live_jobs,
                        place,
                        main_draft,
                        guide,
                        renaming_thread,
                        rename_draft,
                        false,
                    ),
                }
            } else if let t = thread {
                conversation(
                    a,
                    ag,
                    who,
                    direct,
                    .some(t),
                    live_jobs,
                    place,
                    main_draft,
                    guide,
                    renaming_thread,
                    rename_draft,
                    false,
                )
            } else if let t = archived_thread {
                conversation(
                    a,
                    ag,
                    who,
                    direct,
                    .some(t),
                    live_jobs,
                    place,
                    main_draft,
                    guide,
                    renaming_thread,
                    rename_draft,
                    true,
                )
            } else {
                conversation(
                    a,
                    ag,
                    who,
                    direct,
                    .none,
                    live_jobs,
                    place,
                    main_draft,
                    guide,
                    renaming_thread,
                    rename_draft,
                    false,
                )
            }
        }
        inspector: {
            if inspector_open {
                workspace_inspector(a, ag, who, subs, active_sub, place, quick_task)
            }
        }
    }
}

/// Contextual right-hand cockpit inspired by the Roster workspace inspector: shows sub-agent
/// details when focused on a sub-agent, otherwise live Sub-Agents, Tasks & Reviews, quick task
/// capture, and recent workspace briefs.
view workspace_inspector(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    subs: List<workspace.Agent>,
    active_sub: Option<workspace.Agent>,
    place: State<Text>,
    quick_task: State<Text>,
) {
    state inspector_tab: Text = "active"
    let assigned_open = tasks.tasks.items.filter(
        t -> t.assignee == .some(who) and not tasks.closed(t.status) and t.title.trim() != "",
    )
    let other_open = tasks.tasks.items.filter(
        t -> t.assignee != .some(who) and not tasks.closed(t.status) and t.title.trim() != "",
    )
    let live_subs = subs.filter(s -> is_sub_active(s)).count()
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group) {
            ui.ToggleGroup(
                selected: if inspector_tab == "up_next" {
                    1
                } else if inspector_tab == "sub_agents" { 2 } else { 0 },
                fill: true,
            ) {
                ui.Segment(std.say("Active")) {
                    on press: set(inspector_tab, "active")
                }
                ui.Segment(std.say("Up next")) {
                    on press: set(inspector_tab, "up_next")
                }
                ui.Segment(std.say("Agents")) {
                    on press: set(inspector_tab, "sub_agents")
                }
            }
            if let sub_ag = active_sub {
                if let sub = sub_ag.sub {
                    row(gap: .tight, align: .center) {
                        ui.Text(std.say("Sub-agent"), role: .label)
                        spacer()
                        sub_badge(sub)
                    }
                    ui.Text(sub.job, role: .title)
                    if sub.line.trim() != "" and sub.line != sub.job {
                        ui.Text(sub.line, role: .caption, secondary: true)
                    }
                    let model_label = if let m = sub_ag.model {
                        friendly_model_name("", m)
                    } else { active_model_display(ag) }
                    if model_label != "" {
                        row(gap: .tight, align: .center) {
                            ui.Icon(.sparkles, size: .small)
                            ui.Text(model_label, role: .caption, secondary: true)
                        }
                    }
                    row(gap: .tight, align: .center, wrap: true) {
                        if sub.stands == .working or sub.stands == .needs_person {
                            ui.Button(
                                std.say("Stop"),
                                icon: .square,
                                role: .destructive,
                                size: .small,
                            ) {
                                on press: workspace.stop_sub_agent(
                                    workspace.agents,
                                    agent: sub_ag.id,
                                )
                            }
                        }
                        ui.Button(
                            std.say("All sub-agents"),
                            icon: .users,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: set(place, "/sub-agents")
                        }
                    }
                    produced_items(sub.produced)
                    ui.Rule()
                }
            }
            if inspector_tab == "sub_agents" {
                stack(gap: .tight) {
                    row(gap: .tight, align: .center) {
                        ui.Text(std.say("Sub-agents"), role: .label)
                        if live_subs > 0 {
                            ui.Badge("{live_subs}", tone: .info)
                        }
                        spacer()
                        ui.Button(std.say("Delegate"), icon: .plus, role: .plain, size: .small) {
                            on press: set(place, "/start-sub-agent")
                        }
                    }
                    if subs.is_empty() {
                        ui.Text(
                            std.say("No active sub-agents. Delegate background work anytime."),
                            role: .caption,
                            secondary: true,
                        )
                    } else {
                        for s in work_order(subs).take(10) {
                            if let sub = s.sub {
                                ui.ListRow(
                                    sub.job,
                                    secondary: chat.standing(sub),
                                    icon: if sub.stands == .needs_person {
                                        .hand
                                    } else if sub.stands == .failed {
                                        .triangle_alert
                                    } else if sub.stands == .stopped {
                                        .square
                                    } else if sub.stands == .done { .circle_check } else { .bot },
                                    selected: place == "/sub/{s.id}",
                                    dense: true,
                                ) {
                                    on activate: chat
                                        .prepare_agent_draft(
                                            chat.conversations,
                                            s.id,
                                        )
                                        .then(
                                            set(place, "/sub/{s.id}"),
                                        )
                                }
                            }
                        }
                    }
                }
            } else if inspector_tab == "up_next" {
                stack(gap: .tight) {
                    row(gap: .tight, align: .center) {
                        ui.Text(std.say("Up next"), role: .label)
                        if not other_open.is_empty() {
                            ui.Badge("{other_open.count()}", tone: .neutral)
                        }
                        spacer()
                        ui.Button(
                            std.say("All"),
                            icon: .arrow_up_right,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: set(place, "/work")
                        }
                    }
                    row(gap: .tight, align: .center) {
                        ui.TextInput(bind: quick_task, placeholder: std.say("Assign a task…")) {
                            on submit: if quick_task.trim() != "" {
                                tasks
                                    .new_task(
                                        tasks.tasks,
                                        title: quick_task.trim(),
                                        assignee: .some(who),
                                    )
                                    .then(set(quick_task, ""))
                            } else { set(quick_task, "") }
                        }
                    }
                    if other_open.is_empty() {
                        ui.Text(
                            std.say("No open tasks in this workspace."),
                            role: .caption,
                            secondary: true,
                        )
                    } else {
                        for t in other_open.take(10) {
                            ui.ListRow(t.title, icon: .circle, dense: true) {
                                on activate: open(t, view: tasks.task_page)
                            }
                        }
                    }
                }
            } else {
                // Active tab: live sub-agents + assigned assistant tasks + recent activity (Xaver RosterInspector)
                stack(gap: .tight) {
                    row(gap: .tight, align: .center) {
                        ui.Text(std.say("Tasks"), role: .label)
                        if not assigned_open.is_empty() {
                            ui.Badge("{assigned_open.count()}", tone: .info)
                        }
                        spacer()
                        ui.Button(
                            std.say("All"),
                            icon: .arrow_up_right,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: set(place, "/work")
                        }
                    }
                    row(gap: .tight, align: .center) {
                        ui.TextInput(bind: quick_task, placeholder: std.say("Assign a task…")) {
                            on submit: if quick_task.trim() != "" {
                                tasks
                                    .new_task(
                                        tasks.tasks,
                                        title: quick_task.trim(),
                                        assignee: .some(who),
                                    )
                                    .then(set(quick_task, ""))
                            } else { set(quick_task, "") }
                        }
                    }
                    if assigned_open.is_empty() {
                        ui.Text(
                            std.say("No open tasks in this workspace."),
                            role: .caption,
                            secondary: true,
                        )
                    } else {
                        for t in assigned_open.take(6) {
                            ui.ListRow(t.title, icon: .bot, dense: true) {
                                on activate: open(t, view: tasks.task_page)
                            }
                        }
                    }
                }
                if live_subs > 0 {
                    ui.Rule()
                    stack(gap: .tight) {
                        row(gap: .tight, align: .center) {
                            ui.Text(std.say("Sub-agents"), role: .label)
                            if live_subs > 0 {
                                ui.Badge("{live_subs}", tone: .info)
                            }
                            spacer()
                            ui.Button(
                                std.say("Delegate"),
                                icon: .plus,
                                role: .plain,
                                size: .small,
                            ) {
                                on press: set(place, "/start-sub-agent")
                            }
                        }
                        for s in work_order(subs.filter(s -> is_sub_active(s))).take(4) {
                            if let sub = s.sub {
                                ui.ListRow(
                                    sub.job,
                                    secondary: chat.standing(sub),
                                    icon: if sub.stands == .needs_person {
                                        .hand
                                    } else if sub.stands == .failed {
                                        .triangle_alert
                                    } else if sub.stands == .stopped {
                                        .square
                                    } else if sub.stands == .done { .circle_check } else { .bot },
                                    selected: place == "/sub/{s.id}",
                                    dense: true,
                                ) {
                                    on activate: chat
                                        .prepare_agent_draft(
                                            chat.conversations,
                                            s.id,
                                        )
                                        .then(
                                            set(place, "/sub/{s.id}"),
                                        )
                                }
                            }
                        }
                    }
                }
                if let summary = history.history.summary {
                    let recent_briefs = summary.briefs.filter(b -> b.title.trim() != "").take(3)
                    if not recent_briefs.is_empty() {
                        ui.Rule()
                        stack(gap: .tight) {
                            ui.Text(std.say("Recent activity"), role: .label)
                            for b in recent_briefs {
                                ui.ListRow(b.title, icon: .clock, dense: true) {
                                    on activate: ask(
                                            a,
                                            RichText(std.say("Catch me up on {b.title}")),
                                        )
                                        .then(
                                            set(place, "/chat"),
                                        )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Overview of all sub-agents started by the assistant: live status, current step, outputs,
/// and recent history. Older jobs remain accessible without mounting the entire archive.
view sub_agents_panel(
    a: Assistant,
    ag: workspace.Agent,
    subs: List<workspace.Agent>,
    place: State<Text>,
) {
    state history_limit: Int = 8
    state answering: Text = ""
    state sent_to: Text = ""
    let ordered = work_order(subs)
    let history_jobs = ordered.filter(s -> not is_sub_active(s))
    let working = ordered.filter(s -> s.sub?.stands == .some(.working)).count()
    let waiting = ordered.filter(s -> s.sub?.stands == .some(.needs_person)).count()
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, fill) {
            if not subs.is_empty() {
                row(gap: .related, align: .center, wrap: true) {
                    if waiting > 0 {
                        ui.Badge("Needs you ({waiting})", tone: .warning)
                    }
                    if working > 0 {
                        ui.Badge("Working ({working})", tone: .info)
                    }
                    spacer()
                    ui.Button("Start a sub-agent", icon: .plus, role: .primary) {
                        on press: set(place, "/start-sub-agent")
                    }
                }
            }
            if ag.state == .paused {
                row(gap: .related, align: .center, padding: .tight) {
                    ui.Badge("Paused", tone: .warning)
                    ui.Text(
                        "{ag.name} is paused. Resume it to start new sub-agents.",
                        role: .caption,
                        secondary: true,
                        fill: 1.0,
                    )
                    ui.Button("Resume assistant", icon: .play, size: .small, role: .primary) {
                        on press: toggle_pause_assistant(a)
                    }
                }
            }
            if subs.is_empty() {
                ui.EmptyState(
                    "No sub-agents yet",
                    icon: .users,
                    message: "Start a sub-agent to delegate research, edits, or background tasks without leaving your main conversation.",
                    action: "Start a sub-agent",
                ) {
                    on act: set(place, "/start-sub-agent")
                }
            } else {
                stack(gap: .related) {
                    for s in ordered.filter(s -> is_sub_active(s)) {
                        if let sub = s.sub {
                            sub_agent_card(a, s, sub, place, answering, sent_to)
                        }
                    }
                }
                if not history_jobs.is_empty() {
                    ui.Text("History", role: .label, secondary: true)
                    stack(gap: .related) {
                        for s in history_jobs.take(history_limit) {
                            if let sub = s.sub {
                                sub_agent_card(a, s, sub, place, answering, sent_to)
                            }
                        }
                        if history_jobs.len() > history_limit {
                            ui.Button("Show older jobs", icon: .chevron_down, role: .plain) {
                                on press: set(history_limit, history_limit + 16)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Shared status badge for a sub-agent's standing.
view sub_badge(sub: workspace.Sub) {
    ui.Badge(
        chat.standing(sub),
        tone: if sub.stands == .working {
            .info
        } else if sub.stands == .needs_person {
            .warning
        } else if sub.stands == .failed {
            .danger
        } else if sub.stands == .done { .success } else { .neutral },
    )
}

/// Shared output badges/links produced by a sub-agent.
view produced_items(items: List<workspace.Produced>) {
    if not items.is_empty() {
        row(gap: .tight, wrap: true, align: .center) {
            for item in items {
                if let url = item.url {
                    ui.Link(url, label: item.label)
                } else {
                    ui.Badge(item.label, tone: .neutral)
                }
            }
        }
    }
}

/// Open the conversation from the whole card. Keep Stop out of the primary tap target.
view sub_agent_card(
    a: Assistant,
    s: workspace.Agent,
    sub: workspace.Sub,
    place: State<Text>,
    answering: State<Text>,
    sent_to: State<Text>,
) {
    ui.Card(item: s, accessible_name: sub.job) {
        on activate: chat
            .prepare_agent_draft(chat.conversations, s.id)
            .then(set(place, "/sub/{s.id}"))
        body: {
            stack(gap: .related) {
                row(gap: .related, align: .center) {
                    if sub.stands == .working {
                        ui.Spinner(label: "", beside: .caption)
                    }
                    sub_badge(sub)
                    row(gap: .tight, align: .center, fill) {
                        ui.Text(s.name, role: .caption, lines: 1, truncate)
                        if answering != s.id and sub.role.trim() != "" and sub.role != s.name {
                            ui.Text(
                                sub.role,
                                role: .caption,
                                secondary: true,
                                lines: 1,
                                truncate,
                                fill,
                            )
                        }
                    }
                    if sub.stands == .needs_person and answering == s.id {
                        ui.Button(
                            "Close reply",
                            icon: .x,
                            role: .plain,
                            icon_only: true,
                            size: .small,
                        ) {
                            on press: set(answering, "")
                        }
                    }
                    if is_sub_active(s) {
                        ui.MenuButton(
                            "Job actions",
                            icon: .ellipsis,
                            role: .plain,
                            icon_only: true,
                        ) {
                            ui.MenuItem("Stop sub-agent", icon: .square, destructive: true) {
                                on choose: stop_sub_agent(a, agent_id: s.id)
                            }
                        }
                    } else {
                        ui.Icon(.chevron_right, size: .small)
                    }
                }
                ui.Text(sub.job, role: .subheading, lines: 3)
                if sub.line.trim() != "" and sub.line != sub.job {
                    ui.Text(sub.line, role: .body, secondary: sub.stands != .needs_person, lines: 3)
                }
                if sub.stands == .needs_person {
                    if let who = chat.agent_member(s) {
                        let conversation = conversation_with(invoker.principal(), who)
                        if answering == s.id {
                            if let direct = conversation {
                                if let draft = chat.draft_for(chat.conversations, direct, invoker) {
                                    chat.draft_files(draft)
                                    std.composer_draft(
                                        draft,
                                        "Reply",
                                        chat
                                            .send(
                                                direct,
                                                body: draft.body,
                                                attachments: draft.files,
                                                draft: .some(draft),
                                            )
                                            .then(
                                                set(sent_to, s.id),
                                            ),
                                        speakers: [who],
                                        attach: .some(file.choose(chat.attach(draft))),
                                        ready: not draft.files.is_empty(),
                                    )
                                    // Keep the field mounted until the job moves on.
                                    // A refused send can restore the same draft here.
                                    if sent_to == s.id {
                                        if draft.body.is_empty() and draft.files.is_empty() {
                                            ui.Badge("Reply sent", tone: .success)
                                        }
                                        after 3s: set(sent_to, "")
                                    }
                                }
                            }
                        } else {
                            row(gap: .related, align: .center) {
                                ui.Button("Reply", icon: .reply, size: .small) {
                                    on press: chat
                                        .prepare_agent_draft(
                                            chat.conversations,
                                            s.id,
                                        )
                                        .then(
                                            set(answering, s.id),
                                        )
                                }
                            }
                        }
                    }
                }
                produced_items(sub.produced)
            }
        }
    }
}

/// Starting a sub-agent from Assistant: enter the job, hand it to the assistant, and return to the
/// main conversation where the assistant starts and reports on it.
view start_sub_agent_pane(a: Assistant, ag: workspace.Agent, place: State<Text>) {
    state job: Text = ""
    state attempted: Bool = false
    let trouble = if not attempted {
        ""
    } else if ag.state == .paused {
        std.say("Resume your assistant before starting a sub-agent")
    } else if job.trim() == "" { std.say("Say what the job is first") } else { "" }
    let submit = if ag.state == .paused or job.trim() == "" {
        set(attempted, true)
    } else {
        start_sub_agent(a, job: job)
            .then(set(attempted, false))
            .then(set(job, ""))
            .then(set(place, "/chat"))
    }
    let cancel = set(attempted, false).then(set(place, "/sub-agents"))
    ui.Scroll(fill_height: true, centre: true, reveals_focus: true) {
        stack(
            gap: .sibling,
            padding: if space.compact { .related } else { .group },
            max: 42rem,
            fill,
        ) {
            stack(gap: .tight) {
                ui.Text("What’s the goal?", role: .title)
                ui.Text("Follow progress in the main chat.", role: .body, secondary: true)
            }
            if ag.state == .paused {
                ui.Banner(
                    "Paused",
                    message: "{ag.name} is paused. Resume it to start new sub-agents.",
                    kind: .warning,
                    action: "Resume assistant",
                ) {
                    on act: toggle_pause_assistant(a)
                }
            }
            ui.TextInput(
                bind: job,
                lines: 4,
                placeholder: "Describe the task",
                autofocus: true,
                invalid: trouble != "",
                message: trouble,
                message_tone: .error,
                message_icon: .triangle_alert,
            ) {
                on submit: submit
                on cancel: cancel
            }
            row(gap: .related, align: .center, distribute: .end) {
                ui.Button("Cancel", role: .plain) {
                    on press: cancel
                }
                ui.Button(
                    "Start",
                    icon: .play,
                    role: .primary,
                    enabled: ag.state != .paused,
                    description: if ag.state == .paused {
                        "Resume your assistant before starting a sub-agent"
                    } else { "" },
                ) {
                    on press: submit
                }
            }
        }
    }
}

/// One sub-agent's own view: its job, role, live status, current step, stop control, parent
/// breadcrumb, child sub-agents, and direct conversation reusing the shared transcript and composer.
view sub_agent_pane(
    a: Assistant,
    root_ag: workspace.Agent,
    s: workspace.Agent,
    all_subs: List<workspace.Agent>,
    place: State<Text>,
) {
    state typed: RichText = RichText("")
    state replying: Option<chat.Message> = .none
    state reply_scope: Text = ""
    state editing: Option<chat.Message> = .none
    state edit_scope: Text = ""
    state revised: RichText = RichText("")
    state pending_scope: Text = ""
    state pending_timed_out: Text = ""
    state insertions: Int = 0
    let scope: Text = place
    let active_reply: Option<chat.Message> = if reply_scope == scope { replying } else { .none }
    let active_edit: Option<chat.Message> = if edit_scope == scope { editing } else { .none }
    let member = chat.agent_member(s)
    let held = if let who = member {
        conversation_with(invoker.principal(), who)
    } else { .none }
    let said: List<chat.Message> = if let d = held { d.messages } else { [] }
    let unseen = if let d = held { first_unseen(d) } else { .none }
    let turn = active_turn(said)
    let failed_turn = last_failed_turn(said)
    let stop: Option<Action> = if let t = turn {
        .some(host.cancel(t.record).then(set(pending_scope, "")))
    } else { .none }
    let children = all_subs.filter(
        c -> match c.sub {
            .some(cs) => cs.started_by == s.id,
            .none => false,
        },
    )
    ui.Docked {
        foot: {
            if let who = member {
                composer_bar(
                    a,
                    s,
                    who,
                    held,
                    .none,
                    typed,
                    insertions,
                    "Message {s.name}",
                    stop,
                    said,
                    place,
                    set(pending_timed_out, "").then(set(pending_scope, place)),
                    active_reply,
                    replying,
                )
            }
        }
        stack(gap: .related, fill) {
            if let sub = s.sub {
                let active = sub.stands == .working or sub.stands == .needs_person
                let parent_sub = all_subs.find(p -> p.id == sub.started_by)
                let back_label = if let ps = parent_sub {
                    match ps.sub {
                        .some(psub) => psub.job,
                        .none => ps.name,
                    }
                } else { root_ag.name }
                let back_path = if let ps = parent_sub { "/sub/{ps.id}" } else { "/chat" }
                stack(gap: .tight, padding: .group) {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Button(back_label, icon: .arrow_left, role: .plain, size: .small) {
                            on press: chat
                                .prepare_agent_draft(
                                    chat.conversations,
                                    sub.started_by,
                                )
                                .then(set(place, back_path))
                        }
                        spacer()
                        sub_badge(sub)
                        if active {
                            ui.Button("Stop", icon: .square, role: .destructive, size: .small) {
                                on press: stop_sub_agent(a, agent_id: s.id)
                            }
                        }
                    }
                    ui.Text(sub.job, role: .heading)
                    if sub.role.trim() != "" {
                        ui.Text(sub.role, role: .caption, secondary: true)
                    }
                    if sub.line.trim() != "" {
                        ui.Text(sub.line, role: .caption, secondary: true)
                    }
                    produced_items(sub.produced)
                    if not children.is_empty() {
                        stack(gap: .tight) {
                            ui.Text(std.say("Sub-agents"), role: .caption, secondary: true)
                            for kid in children {
                                if let ksub = kid.sub {
                                    ui.ListRow(
                                        ksub.job,
                                        secondary: chat.standing(ksub),
                                        icon: if ksub.stands == .needs_person {
                                            .hand
                                        } else if ksub.stands == .failed {
                                            .triangle_alert
                                        } else if ksub.stands == .stopped {
                                            .square
                                        } else if ksub.stands == .done {
                                            .circle_check
                                        } else { .bot },
                                    ) {
                                        on activate: chat
                                            .prepare_agent_draft(
                                                chat.conversations,
                                                kid.id,
                                            )
                                            .then(
                                                set(place, "/sub/{kid.id}"),
                                            )
                                    }
                                }
                            }
                        }
                    }
                    ui.Text(
                        "It cannot read the main chat. Its conversation here is its own.",
                        role: .caption,
                        secondary: true,
                    )
                }
            }
            if said.is_empty() {
                ui.EmptyState(
                    "No messages with {s.name} yet",
                    icon: .users,
                    message: "Send a message below to steer or check in on this sub-agent.",
                )
            } else if let who = member {
                transcript(
                    held,
                    .none,
                    said,
                    unseen,
                    pending_scope == scope,
                    turn,
                    who,
                    scope,
                    place,
                    replying,
                    reply_scope,
                    active_edit,
                    editing,
                    edit_scope,
                    revised,
                )
                working_hint(
                    s,
                    said.last(),
                    turn,
                    failed_turn,
                    pending_scope,
                    pending_timed_out,
                    scope,
                    place,
                )
            }
        }
    }
}

/// Skills panel: workspace-shared skills that teach the assistant and its sub-agents how work is
/// done here.
view skills_panel(selected_skill: State<Option<chat.Skill>>) {
    if let sk = selected_skill {
        stack(gap: .related, fill) {
            row(gap: .tight, align: .center, padding: .related) {
                ui.Button("All skills", icon: .arrow_left, role: .plain, size: .small) {
                    on press: set(selected_skill, .none)
                }
            }
            chat.skill(sk)
        }
    } else {
        stack(gap: .related, fill) {
            stack(gap: .tight, padding: .group) {
                row(gap: .related, align: .center) {
                    ui.Text("Skills", role: .title)
                    let count = chat.conversations.skills.count()
                    if count > 0 {
                        ui.Badge("{count} active", tone: .info)
                    }
                }
                ui.Text(
                    "Skills define repeatable workflows, output formats, and preferred models for your assistant and sub-agents.",
                    role: .caption,
                    secondary: true,
                )
            }
            chat.skills(chat.conversations)
        }
    }
}

/// Supervision: status & pause/resume controls, model and daily budget, capability & grant
/// visibility, connected devices, sub-agent limits, and editable standing instructions.
view supervision_pane(
    a: Assistant,
    ag: workspace.Agent,
    subs: List<workspace.Agent>,
    place: State<Text>,
) {
    state editing_instruction: Bool = false
    state draft_instruction: Text = ""
    let paused = ag.state == .paused
    let active_subs = subs.filter(s -> is_sub_active(s)).count()
    let approved_devices = ag.runs_on.filter(r -> r.certificate != .none).count()
    let pending_devices = ag.runs_on
        .filter(r -> r.ticket != .none and r.certificate == .none)
        .count()
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, fill) {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Supervision", role: .title)
                ui.Badge(
                    if paused { "Paused" } else { "Active" },
                    tone: if paused { .warning } else { .success },
                )
                spacer()
                ui.Button(
                    if paused { "Resume assistant" } else { "Pause assistant" },
                    icon: if paused { .play } else { .pause },
                    role: if paused { .primary } else { .plain },
                    size: .small,
                ) {
                    on press: toggle_pause_assistant(a)
                }
            }
            ui.Card(title: if paused { "{ag.name} is paused" } else { "{ag.name} is on" }) {
                stack(gap: .related) {
                    stack(gap: .tight) {
                        ui.Text("Model & reasoning", role: .label)
                        row(gap: .tight, align: .center, wrap: true) {
                            model_controls(ag, place)
                        }
                    }
                    stack(gap: .tight) {
                        ui.Text("Spent today", role: .label)
                        ui.Text(chat.spend_words(ag))
                    }
                }
            }
            ui.Card(title: "Capabilities and grants") {
                stack(gap: .related) {
                    ui.Text(
                        "The assistant acts within your workspace permissions and asks before actions that require approval.",
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .tight, wrap: true, align: .center) {
                        if let at_once = ag.sub_at_once {
                            ui.Badge("Up to {at_once} sub-agents", tone: .neutral)
                        }
                        if let depth = ag.sub_depth {
                            ui.Badge("Depth {depth}", tone: .neutral)
                        }
                        if approved_devices > 0 {
                            ui.Badge("{approved_devices} approved devices", tone: .success)
                        }
                        if pending_devices > 0 {
                            ui.Badge("{pending_devices} awaiting approval", tone: .warning)
                        }
                    }
                    row(gap: .tight, align: .center) {
                        ui.Button(
                            "Workspace permissions",
                            icon: .shield,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: open_permissions_settings(a)
                        }
                    }
                }
            }
            ui.Card(title: "Instructions") {
                stack(gap: .related) {
                    if editing_instruction {
                        ui.TextInput(
                            bind: draft_instruction,
                            lines: 5,
                            placeholder: "Enter workspace instructions",
                            autofocus: true,
                        ) {
                            on cancel: set(editing_instruction, false)
                        }
                        row(gap: .tight, align: .center) {
                            ui.Button(
                                "Save instructions",
                                icon: .check,
                                role: .primary,
                                size: .small,
                            ) {
                                on press: update_instruction(a, instruction: draft_instruction)
                                    .then(
                                        set(editing_instruction, false),
                                    )
                            }
                            ui.Button("Cancel", role: .plain, size: .small) {
                                on press: set(editing_instruction, false)
                            }
                        }
                    } else {
                        let instr = (ag.instruction ?? "").trim()
                        if instr != "" {
                            ui.Text(instr, role: .body, secondary: true)
                        } else {
                            ui.Text(
                                "Using default assistant instructions.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                        row(gap: .tight, align: .center) {
                            ui.Button(
                                "Edit instructions",
                                icon: .pencil,
                                role: .plain,
                                size: .small,
                            ) {
                                on press: set(draft_instruction, ag.instruction ?? "")
                                    .then(
                                        set(editing_instruction, true),
                                    )
                            }
                        }
                    }
                }
            }
            ui.Card(title: "Sub-agents") {
                stack(gap: .related) {
                    ui.Text(
                        if subs.is_empty() {
                            "No sub-agents running"
                        } else if active_subs > 0 {
                            "{active_subs} active of {subs.len()} sub-agents"
                        } else { "{subs.len()} sub-agents" },
                        secondary: true,
                    )
                    row(gap: .tight, align: .center) {
                        ui.Button("View sub-agents", icon: .users, role: .plain, size: .small) {
                            on press: set(place, "/sub-agents")
                        }
                        ui.Button("Start a sub-agent", icon: .plus, role: .plain, size: .small) {
                            on press: set(place, "/start-sub-agent")
                        }
                    }
                }
            }
        }
    }
}

/// A missing chat service must not block local setup or discard a draft.
/// Closing the guide leaves the original error and recovery action intact.
template view setup_fallback(guide: State<Bool>, content: View) {
    if guide {
        ui.Scroll(fill_height: true, centre: true, reveals_focus: true) {
            stack(padding: .section, align: .center, fill) {
                stack(gap: .section, max: 1rem * (space.width - 2.0).min(28.0)) {
                    setup_tools(set(guide, false))
                    content
                }
            }
        }
    } else {
        content
    }
}

fn setup_question() -> Text {
    std.say(
        "Show me how to back up my identity and workspace, check access, connect accounts and add another device. Don’t change anything.",
    )
}

/// Fill the same editable question before and after connecting a model.
/// Sending it or assigning it as a workspace task is a separate decision.
view setup_starter(draft: State<RichText>, guide: State<Bool>) {
    if draft.is_empty() {
        ui.Button("Help me set up Tilo", icon: .list_checks, role: .plain) {
            on press: set(guide, true).then(set(draft, RichText(setup_question())))
        }
    }
}

view setup_tools(close: Action) {
    stack(gap: if space.compact { .none } else { .related }) {
        row(align: .center, gap: .related) {
            ui.Text("Set up your workspace", role: .title, fill: 1.0)
            ui.Button("Close guide", icon: .x, icon_only: true, role: .plain) {
                on press: close
            }
        }
        stack(gap: .none) {
            let listed = device.devices
            let signed_in = unreadable(listed) == .none and listed.signed_in
            let progress = if signed_in and listed.arriving.any(source -> source.keys) {
                std.say("Keep your other device online to receive your keys.")
            } else if signed_in and listed.arriving.any(source -> source.records > 0) {
                std.say("This device can’t open some of your records yet.")
            } else { "" }
            ui.ListRow(
                "Identity and devices",
                icon: .monitor_smartphone,
                secondary: progress,
                secondary_lines: 4,
                mark: .arrow_up_right,
            ) {
                on activate: session.open_settings(link: "settings://devices_sync")
            }
            if signed_in
                and (not listed.arriving.is_empty() or listed.devices.any(one -> not one.local)) {
                ui.ListRow("Review recent changes", icon: .history, mark: .arrow_up_right) {
                    on activate: session.open_app(app: "so.tilo.activity")
                }
            }
            // Keep the destination in the local guide, never in the question sent to a model.
            let access = workspace.access
            let check = std.say("Check who can see imported files")
            let audience = if unreadable(access) != .none or not access.known {
                check
            } else if let gov = access.governance {
                if gov.name.trim() == "" {
                    check
                } else if gov.sole_member {
                    std.say("{gov.name} · You’re the only member")
                } else {
                    std.say("You share {gov.name}. Check access before importing.")
                }
            } else { check }
            ui.ListRow(
                "People and access",
                icon: .users,
                secondary: audience,
                secondary_lines: 4,
                mark: .arrow_up_right,
            ) {
                on activate: session.open_settings(link: "settings://workspace")
            }
            ui.ListRow("Bring files over", icon: .hard_drive, mark: .arrow_up_right) {
                on activate: session.open_app(app: "so.tilo.migrate")
            }
            ui.ListRow("Connect accounts", icon: .mail, mark: .arrow_up_right) {
                on activate: session.open_settings(link: "settings://accounts")
            }
            ui.ListRow("Workspace backups", icon: .archive, mark: .arrow_up_right) {
                on activate: session.open_app(app: "so.tilo.backups")
            }
        }
    }
}

/// The first question stays editable while the person connects a model.
/// Starting a chat creates the workspace agent, never sends a draft.
view making(a: Assistant, draft: State<RichText>, p: models.ModelProviders, guide: State<Bool>) {
    state trouble: Text = ""
    state choosing: Bool = false
    state dismissed: Bool = false
    state sign_in: Text = ""
    let connection = default_connection(p.providers.filter(x -> offers_models(x)))
    let ready = connection != .none
    let show_picker = not ready
        and (choosing or not guide and not dismissed and p.providers.any(x -> needs_key(x)))
    let close_picker = set(choosing, false).then(set(dismissed, true))
    stack(gap: .none, fill) {
        ui.Scroll(fill_height: true, centre: true, reveals_focus: true) {
            stack(gap: .group, padding: .section, align: .center, fill) {
                stack(
                    gap: if guide and space.compact { .related } else { .group },
                    align: .stretch,
                    max: 1rem * (space.width - 2.0).min(40.0),
                ) {
                    if guide {
                        setup_tools(set(guide, false).then(set(dismissed, true)))
                    } else {
                        // Use the same heading with the picker open or closed so
                        // the draft stays in place. Short panes omit the artwork.
                        let greeting = std.say("What would you like to do?")
                        if space.height >= 42.0 {
                            ui.EmptyState(greeting, icon: .sparkles, introduction: true)
                        } else {
                            row(distribute: .center) {
                                ui.Text(greeting, role: .title)
                            }
                        }
                    }
                    ui.Card {
                        if ready {
                            rich_input(bind: draft, placeholder: "Ask anything") {
                                on submit: {
                                    let result = make_assistant(a)
                                    set(trouble, result)
                                }
                            }
                        } else {
                            rich_input(bind: draft, placeholder: "Ask anything") {
                                on submit: set(choosing, true)
                            }
                        }
                        row(gap: .related, align: .center, wrap: true, padding: .related) {
                            if ready {
                                let model = connection?.default_model ?? ""
                                let label = model_display(connection, model)
                                ui.Button(
                                    if label != "" { label } else { std.say("Models & keys") },
                                    description: std.say("Models & keys"),
                                    icon: if connection?.icon != .none {
                                        connection?.icon
                                    } else { .settings },
                                    role: .bar,
                                ) {
                                    on press: open_model_settings(a)
                                }
                                spacer
                                ui.Button("Start chat", icon: .arrow_right, role: .primary) {
                                    on press: {
                                        let result = make_assistant(a)
                                        set(trouble, result)
                                    }
                                } as set_up
                            } else {
                                ui.Button("Choose a model", icon: .chevron_down, role: .plain) {
                                    on press: set(choosing, true)
                                }
                            }
                        }
                    }
                    // Keep the first line under the caret as typing clears the suggestion.
                    if not guide {
                        row(height: 48dp, align: .center, distribute: .center) {
                            setup_starter(draft, guide)
                        }
                    }
                    if trouble != "" {
                        ui.Text(
                            "You couldn’t start a chat. Check your workspace permissions.",
                            role: .caption,
                        )
                    }
                }
            }
        }
        if show_picker {
            setup(p, sign_in, close: .some(close_picker))
        }
    }
}

/// The conversation with the assistant `who`: messages with avatars, timestamps, model switches,
/// streaming reasoning, attachments, hover quick actions, concise tool traces, inline thread
/// renaming, and a shared prompt bar with file attach, model/effort pickers, and skills.
view conversation(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    live_jobs: List<workspace.Agent>,
    place: State<Text>,
    typed: State<RichText>,
    guide: State<Bool>,
    renaming_thread: State<Option<chat.Thread>>,
    rename_draft: State<Text>,
    archived_view: Bool = false,
) {
    state replying: Option<chat.Message> = .none
    state reply_scope: Text = ""
    state editing: Option<chat.Message> = .none
    state edit_scope: Text = ""
    state revised: RichText = RichText("")
    state pending_scope: Text = ""
    state pending_timed_out: Text = ""
    state insertions: Int = 0
    let scope: Text = place
    let active_reply: Option<chat.Message> = if reply_scope == scope { replying } else { .none }
    let active_edit: Option<chat.Message> = if edit_scope == scope { editing } else { .none }
    let said: List<chat.Message> = if let t = thread {
        t.messages
    } else if let d = held { d.messages } else { [] }
    let unseen = if let t = thread {
        first_unseen(t)
    } else if let d = held { first_unseen(d) } else { .none }
    let turn = active_turn(said)
    let failed_turn = last_failed_turn(said)
    let stop: Option<Action> = if let t = turn {
        .some(host.cancel(t.record).then(set(pending_scope, "")))
    } else { .none }
    let opening = said.is_empty()
        and not archived_view
        and ag.state != .paused
        and renaming_thread == .none
    let guiding = thread == .none and guide
    ui.Docked(centre: opening and not guiding) {
        foot: {
            if archived_view {
                if let t = thread {
                    row(gap: .related, align: .center, padding: .related) {
                        ui.Icon(.archive, size: .small, secondary: true)
                        ui.Text(
                            "This chat is archived. Restore it to keep writing.",
                            role: .caption,
                            secondary: true,
                            fill: 1.0,
                        )
                        ui.Button("Restore chat", icon: .rotate_ccw, size: .small, role: .primary) {
                            on press: chat
                                .archive_thread(t, archived: false)
                                .then(
                                    chat.prepare_thread_draft(chat.conversations, t),
                                )
                                .then(
                                    set(place, "/thread/{t.id()}"),
                                )
                        }
                    }
                }
            } else {
                stack(gap: .tight) {
                    if ag.state == .paused {
                        row(gap: .related, align: .center, padding: .tight) {
                            ui.Badge("Paused", tone: .warning)
                            ui.Text(
                                "{ag.name} is paused and will not answer new messages.",
                                role: .caption,
                                secondary: true,
                                fill: 1.0,
                            )
                            ui.Button("Resume", icon: .play, size: .small, role: .primary) {
                                on press: toggle_pause_assistant(a)
                            }
                        }
                    }
                    composer_bar(
                        a,
                        ag,
                        who,
                        held,
                        thread,
                        typed,
                        insertions,
                        "Message {ag.name}",
                        stop,
                        said,
                        place,
                        set(pending_timed_out, "")
                            .then(set(pending_scope, place))
                            .then(set(guide, false)),
                        active_reply,
                        replying,
                    )
                }
            }
        }
        stack(gap: .none, fill) {
            if let t = thread {
                if renaming_thread == .some(t) {
                    row(gap: .tight, align: .center, padding: .related) {
                        ui.TextInput(
                            bind: rename_draft,
                            placeholder: "Chat title",
                            autofocus: true,
                            fill,
                        ) {
                            on submit: chat
                                .rename_thread(t, rename_draft)
                                .then(set(renaming_thread, .none))
                            on cancel: set(renaming_thread, .none)
                        }
                        ui.Button("Save", icon: .check, role: .primary, size: .small) {
                            on press: chat
                                .rename_thread(t, rename_draft)
                                .then(set(renaming_thread, .none))
                        }
                        ui.Button("Cancel", role: .plain, size: .small) {
                            on press: set(renaming_thread, .none)
                        }
                    }
                    ui.Rule()
                }
            }
            if guiding {
                ui.Scroll(fill_height: true, centre: true, reveals_focus: true) {
                    stack(padding: .section, align: .center, fill) {
                        stack(max: 1rem * (space.width - 2.0).min(28.0)) {
                            setup_tools(set(guide, false))
                            setup_starter(typed, guide)
                        }
                    }
                }
            } else if said.is_empty() {
                welcome(
                    who,
                    thread,
                    live_jobs,
                    place,
                    typed,
                    guide,
                    not archived_view and ag.state != .paused,
                    set(insertions, insertions + 1),
                )
            } else {
                transcript(
                    held,
                    thread,
                    said,
                    unseen,
                    pending_scope == scope,
                    if archived_view { .none } else { turn },
                    who,
                    scope,
                    place,
                    replying,
                    reply_scope,
                    active_edit,
                    editing,
                    edit_scope,
                    revised,
                )
                working_hint(
                    ag,
                    said.last(),
                    turn,
                    failed_turn,
                    pending_scope,
                    pending_timed_out,
                    scope,
                    place,
                )
            }
        }
    }
}

fn draft_command(insertions: Int) -> Option<Text> {
    if insertions > 0 { .some("focus-end:{insertions}") } else { .none }
}

/// Shared prompt bar for both main Assistant chats and sub-agent chats: reply banner, queued
/// attachment chips, rich composer, file attach, model & effort pickers, quick skill launcher,
/// and session cost.
view composer_bar(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    typed: State<RichText>,
    insertions: State<Int>,
    placeholder: Text,
    stop: Option<Action>,
    said: List<chat.Message>,
    place: State<Text>,
    sent: Action,
    active_reply: Option<chat.Message>,
    replying: State<Option<chat.Message>>,
) {
    // Only a local insertion moves the caret. Synced draft changes and
    // returning to an existing chat keep the person's selection.
    let inserted = set(insertions, insertions + 1)
    let format = draft_command(insertions)
    let draft: Option<chat.Draft> = if let t = thread {
        chat.draft_for(chat.conversations, t, invoker)
    } else if let d = held {
        chat.draft_for(chat.conversations, d, invoker)
    } else { .none }
    let recent = recent_turns(said)
    let cost = recent.map(t -> t.cost).sum()
    let tokens = recent.map(t -> turn_tokens(t)).sum()
    let skills = chat.conversations.skills.filter(s -> s.name.trim() != "")
    // Keep the draft in the transcript's reading column even before the
    // first message mounts a list. Sending must not move the controls.
    row(distribute: .center) {
        stack(gap: .tight, align: .stretch, max: 40rem, fill) {
            if let r = active_reply {
                std.reply_banner(r, cancel: set(replying, .none))
            }
            if let d = draft {
                chat.draft_files(d)
            }
            stack(gap: .tight) {
                if let t = thread {
                    if let d = draft {
                        std.composer_draft(
                            d,
                            placeholder,
                            chat
                                .send(
                                    t,
                                    body: d.body,
                                    reply_to: active_reply,
                                    attachments: d.files,
                                    draft: .some(d),
                                )
                                .then(set(replying, .none))
                                .then(sent),
                            speakers: [who],
                            format: format,
                            stop: stop,
                            ready: not d.files.is_empty(),
                        )
                    } else {
                        ui.Button(placeholder, icon: .pencil, fill) {
                            on press: chat.prepare_thread_draft(chat.conversations, t)
                        }
                    }
                } else if ag.sub != .none {
                    if draft == .none or held == .none {
                        ui.Button(placeholder, icon: .pencil, fill) {
                            on press: chat.prepare_agent_draft(chat.conversations, ag.id)
                        }
                    } else if let direct = held {
                        if let d = draft {
                            std.composer_draft(
                                d,
                                placeholder,
                                chat
                                    .send(
                                        direct,
                                        body: d.body,
                                        reply_to: active_reply,
                                        attachments: d.files,
                                        draft: .some(d),
                                    )
                                    .then(set(replying, .none))
                                    .then(sent),
                                speakers: [who],
                                format: format,
                                stop: stop,
                                ready: not d.files.is_empty(),
                            )
                        }
                    }
                } else {
                    std.composer(
                        typed,
                        placeholder,
                        if let d = held {
                            chat
                                .send_with_files(
                                    chat.conversations,
                                    d,
                                    typed,
                                    reply_to: active_reply,
                                )
                                .then(set(replying, .none))
                                .then(sent)
                        } else {
                            chat
                                .write_to(
                                    chat.conversations,
                                    who,
                                    typed,
                                    reply_to: active_reply,
                                )
                                .then(set(replying, .none))
                                .then(sent)
                        },
                        speakers: [who],
                        format: format,
                        stop: stop,
                        ready: if let d = draft { not d.files.is_empty() } else { false },
                    )
                }
                let crowded = not skills.is_empty() and space.width < 34.0
                row(gap: if crowded { .none } else { .tight }, align: .center, wrap: true) {
                    ui.Button(
                        "Attach files",
                        icon: .paperclip,
                        icon_only: true,
                        role: .plain,
                        size: .small,
                    ) {
                        on press: if let t = thread {
                            file.choose(chat.attach_to(chat.conversations, t))
                        } else if let d = held {
                            file.choose(chat.attach_to(chat.conversations, d))
                        } else {
                            file.choose(chat.attach_to_person(chat.conversations, who))
                        }
                    }
                    model_controls(ag, place)
                    if not skills.is_empty() {
                        ui.PopoverButton(
                            "Skills",
                            icon: .book_open,
                            icon_only: crowded,
                            role: .bar,
                            side: .above,
                        ) {
                            stack(gap: .tight) {
                                ui.Scroll(max: 16rem) {
                                    stack(gap: .tight) {
                                        for sk in skills {
                                            ui.ListRow(sk.name, icon: .book_open) {
                                                on activate: {
                                                    let prefix = std.say(
                                                        "Use the {sk.name} skill: ",
                                                    )
                                                    if thread == .none and ag.sub == .none {
                                                        let cur = typed.markdown
                                                        set(typed, RichText("{prefix}{cur}"))
                                                            .then(
                                                                inserted,
                                                            )
                                                    } else if let d = draft {
                                                        chat
                                                            .insert_formatting(
                                                                d,
                                                                prefix,
                                                            )
                                                            .then(
                                                                inserted,
                                                            )
                                                    } else if let t = thread {
                                                        chat.prepare_thread_draft(
                                                            chat.conversations,
                                                            t,
                                                        )
                                                    } else {
                                                        chat.prepare_agent_draft(
                                                            chat.conversations,
                                                            ag.id,
                                                        )
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                ui.Rule()
                                ui.Button(
                                    "Manage skills",
                                    icon: .book_open,
                                    role: .plain,
                                    size: .small,
                                ) {
                                    on press: set(place, "/skills")
                                }
                            }
                        }
                    }
                    spacer()
                    if tokens > 0 or cost > 0.0 {
                        usage_facts(tokens, 0, 0, cost)
                    }
                }
            }
        }
    }
}

/// Keep a prompt and its arriving answer together. The marker still belongs to an
/// older backlog, an unsolicited update or a conversation opened on another device.
fn unread_boundary(
    said: List<chat.Message>,
    unseen: Option<chat.Message>,
    sent_here: Bool,
    me: Actor,
) -> Option<chat.Message> {
    if not sent_here or unseen == .none or said.len() < 2 {
        return unseen
    }
    // The unread cursor identifies a row, but need not carry a loaded Chat resource.
    // Only read the records held by this conversation.
    if let answer = said.last() {
        if let prompt = said.at(said.len() - 2) {
            if unseen == .some(answer)
                and answer.turn != ""
                and answer.reply_to == .some(prompt)
                and created(prompt)?.who == me {
                return .none
            }
        }
    }
    unseen
}

/// Shared virtualized message list for Assistant and sub-agent conversations (O(1) per row so
/// 100k-message conversations scroll and search smoothly).
view transcript(
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    said: List<chat.Message>,
    unseen: Option<chat.Message>,
    sent_here: Bool,
    composer_turn: Option<host.Invoked>,
    who: Actor,
    scope: Text,
    place: State<Text>,
    replying: State<Option<chat.Message>>,
    reply_scope: State<Text>,
    active_edit: Option<chat.Message>,
    editing: State<Option<chat.Message>>,
    edit_scope: State<Text>,
    revised: State<RichText>,
) {
    // Keep a live reply with its prompt across later turns only if this
    // window actually displayed it. An offscreen reply keeps its place in
    // the backlog. This is local presentation, never a shared read receipt.
    state presented: Option<chat.Message> = .none
    let boundary = unread_boundary(said, unseen, sent_here, invoker.principal())
    // Before a lazy row loads, in_view can report its scoped row key.
    // Match the complete resource address on a path boundary in that case.
    let live = if sent_here and boundary == .none { unseen?.id() ?? "" } else { "" }
    let marker: Option<chat.Message> = if sent_here and presented == unseen {
        .none
    } else { boundary }
    ui.VirtualList(
        follow_end: true,
        page_column: true,
        at_measure: true,
        dialogue: true,
        viewer: .some(invoker.principal()),
        unseen_from: marker,
    ) {
        on in_view(shown: List<Text>): set(
            presented,
            if live != ""
                and (shown.last() == .some(live) or shown.last()?.ends_with("/{live}") == true) {
                unseen
            } else { presented },
        )
        for m in said {
            let made = created(m)
            // Only agent turns need neighbors. Share their position across
            // grouping and the model divider, including on streamed updates.
            let position: Option<Int> = if m.turn != "" { said.index_of(m) } else { .none }
            let same_prev = if let i = position {
                i > 0 and said.at(i - 1)?.turn == .some(m.turn)
            } else { false }
            let same_next = if let i = position {
                said.at(i + 1)?.turn == .some(m.turn)
            } else { false }
            let prev_model = if let i = position {
                if same_prev { "" } else { previous_assistant_model(said, m, i) }
            } else { "" }
            let mine = made?.owner == invoker
            let from_agent = if let created_by = made {
                created_by.who.kind() == .agent
            } else { m.turn != "" }
            let record = if m.turn != "" and not same_next { invoked(m.turn) } else { .none }
            let ended_turn: Option<host.Invoked> = if let t = record {
                if t.state == "ended" or t.state == "failed" or t.state == "cancelled" {
                    .some(t)
                } else { .none }
            } else { .none }
            let reply = set(reply_scope, scope).then(set(replying, .some(m)))
            let edit: Option<Action> = if active_edit != .some(m)
                and mine
                and not from_agent
                and not m.body.is_empty() {
                .some(
                    set(edit_scope, scope).then(set(revised, m.body)).then(set(editing, .some(m))),
                )
            } else { .none }
            let fork: Option<Action> = if let d = held {
                if let th = thread {
                    .some(chat.fork_thread(d, th, up_to: .some(m)))
                } else {
                    .some(chat.fork_thread(d, d, up_to: .some(m)))
                }
            } else { .none }
            let resume: Option<Action> = if ended_turn == .none {
                .none
            } else if let th = thread {
                .some(chat.continue_answer(th, m))
            } else if let d = held { .some(chat.continue_answer(d, m)) } else { .none }
            let remove: Option<Action> = if not mine {
                .none
            } else if let th = thread {
                .some(chat.delete(th, m))
            } else if let d = held { .some(chat.delete(d, m)) } else { .none }
            ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                answer(
                    m,
                    held,
                    thread,
                    prev_model,
                    same_prev,
                    same_next,
                    composer_turn,
                    who,
                    place,
                    active_edit,
                    editing,
                    revised,
                    from_agent
                        and not same_next
                        and not m.body.is_empty()
                        and (record == .none or ended_turn != .none),
                    ended_turn,
                    reply,
                    edit,
                    fork,
                    resume,
                    remove,
                    mine,
                )
                menu: {
                    ui.MenuItem(std.say("Reply"), icon: .reply) {
                        on choose: reply
                    }
                    if not m.body.is_empty() {
                        ui.MenuItem(std.say("Copy"), icon: .copy) {
                            on choose: chat.copy_text(m)
                        }
                    }
                    if let do_fork = fork {
                        ui.MenuItem(std.say("Fork from here"), icon: .git_branch) {
                            on choose: do_fork
                        }
                    }
                    if let change = edit {
                        ui.MenuItem(std.say("Edit message"), icon: .pencil) {
                            on choose: change
                        }
                    }
                    if let t = ended_turn {
                        ui.MenuItem(std.say("Regenerate"), icon: .refresh) {
                            on choose: host.retry(t.record)
                        }
                    }
                    if let do_resume = resume {
                        ui.MenuItem(std.say("Continue"), icon: .arrow_right) {
                            on choose: do_resume
                        }
                    }
                    ui.MenuItem(
                        if m.pinned { std.say("Unpin") } else { std.say("Pin") },
                        icon: if m.pinned { .pin_off } else { .pin },
                    ) {
                        on choose: chat.pin(m)
                    }
                    if let do_remove = remove {
                        ui.MenuSeparator()
                        ui.MenuItem(std.say("Delete message"), icon: .trash_2, destructive: true) {
                            on choose: do_remove
                        }
                    }
                }
            }
        }
    }
}

/// One message of the conversation: optional model-switch banner, reply quote, pinned indicator,
/// live/folded reasoning, Markdown body or inline editor, attachments, calm tool trace, linked
/// workspace items and actions.
view answer(
    m: chat.Message,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    prev_model: Text,
    same_prev: Bool,
    same_next: Bool,
    composer_turn: Option<host.Invoked>,
    who: Actor,
    place: State<Text>,
    active_edit: Option<chat.Message>,
    editing: State<Option<chat.Message>>,
    revised: State<RichText>,
    show_actions: Bool,
    ended_turn: Option<host.Invoked>,
    reply: Action,
    edit: Option<Action>,
    fork: Option<Action>,
    resume: Option<Action>,
    remove: Option<Action>,
    mine: Bool,
) {
    if m.turn != "" and not same_prev {
        if let t = invoked(m.turn) {
            let cur_key = turn_model_key(t)
            if cur_key != "" and prev_model != "" and cur_key != prev_model {
                let cur_label = friendly_model_name(t.provider, t.model)
                ui.SectionDivider(std.say("Switched to {cur_label}"))
            }
        }
    }
    if let r = m.reply_to {
        // Hide the redundant quote on the assistant's own direct reply to the preceding prompt
        // when it is not replying to an earlier message; show quotes on explicit user/branched replies.
        if m.turn == "" {
            std.quote(r)
        }
    }
    if m.pinned {
        row(gap: .tight, align: .center) {
            ui.Icon(.pin, size: .small, secondary: true)
            ui.Text("Pinned", role: .caption, secondary: true)
        }
    }
    chat.reasoning(m)
    if active_edit == .some(m) {
        chat.revision(m, [who], editing, revised)
    } else {
        chat.said(m)
    }
    chat.attachments(m)
    if m.turn != "" and not same_next {
        // The answer identifies its own model. A browser may read only the
        // caption for this person's direct conversation with this agent.
        if who.kind() == .agent and chat.writer_of(m) == .some(who) {
            let conversation_id = if let th = thread {
                th.id()
            } else if let d = held { d.id() } else { "" }
            let answer_record = invoked(m.turn)
            let attribution = if answer_record != .none or conversation_id == "" {
                answer_record
            } else {
                invoked("reply-model/{m.turn}/{who.agent()}/{conversation_id}")
            }
            // A caption can arrive later than the reply, or be private. Never
            // infer the answering model from the current picker selection.
            if let t = attribution {
                if t.state == "ended" and t.calls.is_empty() and t.output == "" {
                    let model = friendly_model_name(t.provider, t.model)
                    let usage = turn_tokens(t)
                    if model != "" or usage > 0 or t.cost > 0.0 or t.duration_ms > 0 {
                        row(gap: .tight, align: .center) {
                            if model != "" {
                                ui.Text(
                                    std.say("Answered by {model}"),
                                    lines: 1,
                                    truncate,
                                    role: .caption,
                                    secondary: true,
                                )
                            }
                            if t.duration_ms > 0 {
                                ui.Text(
                                    if model != "" {
                                        "· {chat.format_duration(t.duration_ms)}"
                                    } else { chat.format_duration(t.duration_ms) },
                                    numeric: true,
                                    lines: 1,
                                    role: .caption,
                                    secondary: true,
                                )
                            }
                            if model != "" or usage > 0 or t.cost > 0.0 {
                                ui.PopoverButton(
                                    if usage > 0 or t.cost > 0.0 {
                                        std.say("Usage")
                                    } else { std.say("Model") },
                                    icon: .info,
                                    icon_only: true,
                                    side: .above,
                                ) {
                                    if model != "" {
                                        ui.Text(t.model.trim(), role: .caption)
                                    }
                                    if usage > 0 or t.cost > 0.0 {
                                        usage_facts(usage, t.input_tokens, t.output_tokens, t.cost)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        turn_trace(m, held, thread, place, composer_turn)
        let non_field = linked(m).filter(l -> l.how != .field)
        if not non_field.is_empty() {
            std.linked(m, compact: true)
        }
    }
    // A long answer ends far from its heading. Keep actions with
    // the last line once the turn settles, clear of streaming text.
    if show_actions {
        row(gap: .none, align: .center, wrap: true) {
            button(chat.copy_text(m), icon_only: true)
            ui.Button(std.say("Reply"), icon: .reply, icon_only: true) {
                on press: reply
            }
            if let t = ended_turn {
                ui.Button(std.say("Regenerate"), icon: .refresh, icon_only: true) {
                    on press: host.retry(t.record)
                }
            }
            ui.MenuButton(std.say("More"), icon: .more_horizontal, icon_only: true) {
                if let do_fork = fork {
                    ui.MenuItem(std.say("Fork from here"), icon: .git_branch) {
                        on choose: do_fork
                    }
                }
                if let do_resume = resume {
                    ui.MenuItem(std.say("Continue"), icon: .arrow_right) {
                        on choose: do_resume
                    }
                }
                ui.MenuItem(
                    if m.pinned { std.say("Unpin") } else { std.say("Pin") },
                    icon: if m.pinned { .pin_off } else { .pin },
                ) {
                    on choose: chat.pin(m)
                }
                if let do_remove = remove {
                    ui.MenuSeparator()
                    ui.MenuItem(std.say("Delete message"), icon: .trash_2, destructive: true) {
                        on choose: do_remove
                    }
                }
            }
        }
    } else if active_edit != .some(m) {
        ui.HoverToolbar {
            message_actions(m, held, thread, ended_turn, reply, edit, mine)
        }
    }
}

view message_actions(
    m: chat.Message,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    ended_turn: Option<host.Invoked>,
    reply: Action,
    edit: Option<Action>,
    mine: Bool,
) {
    if not m.body.is_empty() {
        button(chat.copy_text(m), icon_only: true)
    }
    ui.Button(std.say("Reply"), icon: .reply, icon_only: true) {
        on press: reply
    }
    if let d = held {
        ui.Button(std.say("Fork from here"), icon: .git_branch, icon_only: true) {
            on press: if let th = thread {
                chat.fork_thread(d, th, up_to: .some(m))
            } else { chat.fork_thread(d, d, up_to: .some(m)) }
        }
    }
    if let change = edit {
        ui.Button("Edit message", icon: .pencil, icon_only: true) {
            on press: change
        }
    }
    if let t = ended_turn {
        ui.Button("Regenerate", icon: .refresh, icon_only: true) {
            on press: host.retry(t.record)
        }
        if let th = thread {
            button(chat.continue_answer(th, m), icon_only: true)
        } else if let d = held {
            button(chat.continue_answer(d, m), icon_only: true)
        }
    }
    button(chat.pin(m), icon_only: true)
    if mine {
        if let th = thread {
            button(chat.delete(th, m), icon_only: true)
        } else if let d = held {
            button(chat.delete(d, m), icon_only: true)
        }
    }
}

/// Keep the reply and pending decisions in sight as a turn accumulates steps.
/// Completed work stays available in the disclosure, including per-step Undo.
view turn_trace(
    m: chat.Message,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    place: State<Text>,
    composer_turn: Option<host.Invoked>,
) {
    if let t = invoked(m.turn) {
        let total = t.calls.count()
        let active = t.state == "running" or t.state == "waiting"
        let edits = turn_edits(t)
        let made_items = chat.turn_results(t, m)
        // A search can reveal results without editing the workspace.
        let has_changes = not edits.is_empty()
        let summary_undo = t.undoable
            or edits.count() == 1 and edits.first()?.undoable == .some(true)
        // Archived chats have no composer. An older concurrent run needs
        // its own control too, even when it streams text without a tool.
        let separate_stop = active and composer_turn?.record != .some(t.record)
        // A startup error is already the reply. There is no answer to continue.
        let never_started = t.failure == "agent-not-started"
        let recovery = t.state == "failed" or t.state == "cancelled"
        let show_trace = separate_stop
            or total > 0
            or t.failure != ""
            or t.output != ""
            or has_changes
            or not made_items.is_empty()
            or recovery
        if show_trace {
            stack(gap: .tight) {
                // Keep the same disclosure and call positions through completion.
                // A reader inspecting a finished step can stay there as others finish.
                let live_steps = active and total > 0
                let finished = if live_steps {
                    t.calls.count(c -> if let s = invoked(c) { is_step_done(s) } else { false })
                } else { total }
                let inline_approval = live_steps
                    and t.state == "waiting"
                    and t.calls.any(c -> invoked(c)?.state == .some("waiting"))
                let running = live_steps and t.calls.any(c -> invoked(c)?.state == .some("running"))
                let title = if live_steps {
                    turn_progress_label(t, finished, total, inline_approval)
                } else { turn_header(t, total) }
                let has_history = finished > 0
                    or not live_steps
                        and (t.output != ""
                            or recovery
                                and (turn_tokens(t) > 0
                                    or t.cost > 0.0
                                    or t.failure != "" and not never_started))
                if separate_stop and total == 0 {
                    chat.turn_control(t)
                } else if has_history {
                    ui.DisclosureRow(
                        title,
                        dense: true,
                        expanded: if t.state == "failed" { .some(true) } else { .none },
                    ) {
                        trailing: {
                            if live_steps {
                                row(gap: .tight, align: .center) {
                                    if t.state == "waiting" and not inline_approval {
                                        ui.Icon(.hand, size: .small, tone: .warning)
                                    } else if t.state == "running" and not running {
                                        ui.Spinner(label: title, beside: .caption)
                                    }
                                    if t.duration_ms > 0 {
                                        ui.Text(
                                            chat.format_duration(t.duration_ms),
                                            role: .caption,
                                            secondary: true,
                                        )
                                    }
                                    if separate_stop {
                                        chat.turn_control(t)
                                    }
                                }
                            }
                        }
                        for c in t.calls {
                            if let s = invoked(c) {
                                if not live_steps or is_step_done(s) {
                                    chat.turn_step(c, s, summary_undo)
                                }
                            }
                        }
                        if not live_steps {
                            let usage = turn_tokens(t)
                            if usage > 0 or t.cost > 0.0 {
                                usage_facts(usage, t.input_tokens, t.output_tokens, t.cost)
                            }
                            if t.output != "" {
                                ui.DisclosureRow(std.say("Turn output"), dense: true) {
                                    ui.Text(t.output, role: .code)
                                }
                            }
                            if t.failure != ""
                                and not never_started
                                and not t.calls.any(c -> invoked(c)?.failure == .some(t.failure)) {
                                row(gap: .tight, align: .center) {
                                    ui.Icon(.triangle_alert, size: .small, tone: .danger)
                                    ui.Text(
                                        chat.human_failure(t.failure),
                                        role: .caption,
                                        fill: 1.0,
                                    )
                                }
                            }
                        }
                    }
                } else if live_steps
                    and (separate_stop
                        or not inline_approval
                            and (total > 1 or not running or t.state == "waiting")) {
                    row(gap: .tight, align: .center, wrap: true) {
                        if t.state == "waiting" {
                            ui.Icon(.hand, size: .small, tone: .warning)
                        } else if not running {
                            ui.Spinner(label: title, beside: .caption)
                        }
                        ui.Text(title, role: .caption, secondary: true)
                        spacer()
                        if separate_stop {
                            chat.turn_control(t)
                        }
                    }
                }
                if live_steps {
                    // A waiting, failed or cancelled call can still need attention.
                    for c in t.calls {
                        if let s = invoked(c) {
                            if not is_step_done(s) {
                                chat.turn_step(c, s, summary_undo)
                            }
                        }
                    }
                }
                // Recovery actions stay visible even with the step history closed.
                if recovery {
                    row(gap: .group, align: .center, wrap: true) {
                        chat.turn_control(t)
                        if t.state == "failed"
                            and not t.calls.any(c -> invoked(c)?.state == .some("failed")) {
                            ui.Button("Switch model", icon: .sparkles, role: .plain, size: .small) {
                                on press: set(place, "/models")
                            }
                        }
                        if not never_started {
                            if let th = thread {
                                button(chat.continue_answer(th, m), icon_only: true)
                            } else if let d = held {
                                button(chat.continue_answer(d, m), icon_only: true)
                            }
                        }
                    }
                }
                if has_changes {
                    change_summary(t, edits)
                }
                chat.result_rows(made_items, t)
                if active and total == 0 and t.duration_ms >= 1000 {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Text(
                            chat.format_duration(t.duration_ms),
                            role: .caption,
                            secondary: true,
                        )
                    }
                }
            }
        }
    }
}

/// A sent message can wait for a device. Only a running turn has model progress.
view working_hint(
    ag: workspace.Agent,
    last: Option<chat.Message>,
    turn: Option<host.Invoked>,
    failed_turn: Option<host.Invoked>,
    pending_scope: State<Text>,
    pending_timed_out: State<Text>,
    scope: Text,
    place: State<Text>,
) {
    // Every active turn already has a message. Its inline status follows
    // the reply even when another question arrives or the reader scrolls.
    if turn != .none {
    } else if let ft = failed_turn {
        // The reply already owns retry, the failure reason and its recovery actions.
        let shown_in_reply = if let message = last {
            message.turn != "" and invoked(message.turn)?.record == .some(ft.record)
        } else { false }
        if not shown_in_reply {
            let reason = if ft.failure != "" {
                chat.human_failure(ft.failure)
            } else if ft.state == "cancelled" {
                std.say("This reply was stopped before finishing.")
            } else {
                std.say("The assistant couldn't finish this reply.")
            }
            stack(gap: .related, padding: .related, align: .center) {
                ui.EmptyState(reason, icon: .triangle_alert, error: true, inline: true)
                row(gap: .related, align: .center, wrap: true) {
                    ui.Button("Retry", icon: .refresh, role: .primary, size: .small) {
                        on press: host
                            .retry(ft.record)
                            .then(set(pending_timed_out, ""))
                            .then(set(pending_scope, scope))
                    }
                    ui.Button("Switch model", icon: .sparkles, role: .plain, size: .small) {
                        on press: set(pending_scope, "")
                            .then(set(pending_timed_out, ""))
                            .then(set(place, "/models"))
                    }
                }
            }
        }
    } else if pending_scope == scope {
        if let m = last {
            if m.turn == "" and created(m)?.who == invoker.principal() {
                if ag.state == .paused {
                } else if not has_model(models.models) {
                    // The paused banner in the foot explains why no reply is coming.
                    stack(gap: .related, padding: .related, align: .center) {
                        ui.EmptyState(
                            "No AI model is connected",
                            icon: .triangle_alert,
                            message: "Connect or enable a model provider so the assistant can reply.",
                            error: true,
                            inline: true,
                        )
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Button(
                                "Switch model",
                                icon: .sparkles,
                                role: .primary,
                                size: .small,
                            ) {
                                on press: set(pending_scope, "")
                                    .then(
                                        set(pending_timed_out, ""),
                                    )
                                    .then(set(place, "/models"))
                            }
                        }
                    }
                } else if pending_timed_out == scope {
                    row(gap: .related, align: .center, wrap: true, padding: .related) {
                        ui.Text(
                            "No reply yet. Check that a device approved to run your assistant is online.",
                            role: .caption,
                            secondary: true,
                        )
                        ui.Button("Dismiss", role: .plain, size: .small) {
                            on press: set(pending_scope, "").then(set(pending_timed_out, ""))
                        }
                    }
                } else {
                    after 45s: set(pending_timed_out, scope)
                    chat.pending_status(std.say("Waiting for a reply"))
                }
            }
        }
    }
}

/// Reviews open the work directly. Starters prepare an editable first message.
view welcome(
    who: Actor,
    thread: Option<chat.Thread>,
    live_jobs: List<workspace.Agent>,
    place: State<Text>,
    typed: State<RichText>,
    guide: State<Bool>,
    can_send: Bool,
    inserted: Action,
) {
    let roomy = space.height >= 30.0
    stack(gap: .related, align: .center, fill) {
        ui.EmptyState(
            "What can I do for you?",
            icon: .sparkles,
            inline: not roomy,
            introduction: roomy,
        )
        stack(gap: .related, align: .stretch, max: 1rem * (space.width - 2.0).min(28.0)) {
            let decisions = live_jobs.filter(s -> s.sub?.stands == .some(.needs_person)).take(2)
            for s in decisions {
                if let sub = s.sub {
                    let question = if sub.line.trim() != "" { sub.line.trim() } else { sub.job }
                    ui.Button(
                        "{s.name} · {question}",
                        icon: .hand,
                        size: .large,
                        role: .secondary,
                        fill,
                    ) {
                        on press: chat
                            .prepare_agent_draft(
                                chat.conversations,
                                s.id,
                            )
                            .then(set(place, "/sub/{s.id}"))
                    }
                }
            }
            // Open the original task. Its title is workspace data, never a prompt.
            let reviews = tasks.tasks.items
                .filter(
                    t -> t.status == .in_review
                        and t.assignee == .some(who)
                        and (tasks.assignment_requester(t) ?? t.assigned_by)
                            == .some(invoker.principal())
                        and t.title.trim() != "",
                )
                .sort_by(t -> t.assigned_at, desc)
                .take(2 - decisions.count())
            for t in reviews {
                let task = if reviews.count() > 1 { "#{t.number} · {t.title}" } else { t.title }
                ui.Button("Review “{task}”", icon: .eye, size: .large, role: .secondary, fill) {
                    on press: open(t, view: tasks.task_page)
                }
            }
            if can_send {
                ideas(thread, typed, guide, inserted, decisions.is_empty() and reviews.is_empty())
            }
        }
    }
}

enum SuggestionKind {
    recent (icon: .clock)
    skill (icon: .book_open)
}

view suggestion(
    thread: Option<chat.Thread>,
    typed: State<RichText>,
    prompt: Text,
    kind: SuggestionKind,
    inserted: Action,
) {
    // Keep the space under the greeting stable as the person types.
    let draft = if let t = thread {
        chat.draft_for(chat.conversations, t, invoker)
    } else { .none }
    let empty = if let d = draft { d.body.is_empty() } else { thread == .none and typed.is_empty() }
    ui.Button(
        prompt,
        icon: kind.icon(),
        size: .large,
        role: .plain,
        enabled: empty,
        description: "Add to draft",
        fill,
    ) {
        on press: if let d = draft {
            chat.insert_formatting(d, prompt).then(inserted)
        } else {
            set(typed, RichText(prompt)).then(inserted)
        }
    }
}

/// Offer only work already present in this workspace.
view ideas(
    thread: Option<chat.Thread>,
    typed: State<RichText>,
    guide: State<Bool>,
    inserted: Action,
    idle: Bool,
) {
    let brief = if let summary = history.history.summary {
        summary.briefs.find(b -> b.title.trim() != "")
    } else { .none }
    let skill = chat.conversations.skills.find(s -> s.name.trim() != "")
    if idle and thread == .none and brief == .none and skill == .none {
        setup_starter(typed, guide)
    }
    if let b = brief {
        suggestion(thread, typed, std.say("Catch me up on {b.title}"), .recent, inserted)
    }
    if let s = skill {
        suggestion(thread, typed, std.say("Use the {s.name} skill"), .skill, inserted)
    }
}

/// Formats a model's subtitle cleanly: context window + real capabilities, without echoing
/// a redundant lowercase copy of the label (e.g. never `gpt-6.3-astra` under `GPT-6.3-Astra`).
fn model_subtitle(m: models.OfferedModel) -> Text {
    // Ignore a short alias already visible as whole words in the name,
    // but keep distinguishing version numbers and provider prefixes.
    let key = m.id.trim().lower().replace("-", " ")
    let name = m.label.trim().lower().replace("-", " ")
    let base = if " {name} ".contains(" {key} ") { "" } else { m.id }
    let ctx = if let w = m.context_window {
        if w > 0 {
            std.say("{format_token_count(w)} tokens")
        } else { "" }
    } else { "" }
    let vis = if m.vision { std.say("Vision") } else { "" }
    let reason = if not m.supported_reasoning.is_empty() { std.say("Reasoning") } else { "" }
    let parts = [base, ctx, vis, reason].filter(s -> s != "")
    parts.join(" · ")
}

/// Resolve the same connection for the composer, handoff and working status.
/// Only a known provider prefix qualifies a pin. Other slashes belong to the model id.
fn model_provider(
    ag: workspace.Agent,
    offered: List<models.ProviderView>,
) -> Option<models.ProviderView> {
    let pinned = (ag.model ?? "").trim()
    if pinned != "" {
        let prefix = pinned.split("/").first() ?? ""
        if pinned.starts_with("{prefix}/") {
            let named = offered.find(x -> x.id.lower() == prefix.lower())
                ?? offered.find(x -> x.name.lower() == prefix.lower())
            if named != .none {
                return named
            }
        }
        let matching = offered.find(x -> x.models.any(m -> m.id == pinned or m.label == pinned))
        if matching != .none {
            return matching
        }
    }
    default_connection(offered)
}

fn default_connection(offered: List<models.ProviderView>) -> Option<models.ProviderView> {
    let default_id = models.models.default_provider
    offered.find(x -> default_id == .some(x.id)) ?? offered.first()
}

fn pinned_or_default(ag: workspace.Agent, provider: Option<models.ProviderView>) -> Text {
    let pinned = (ag.model ?? "").trim()
    if let connection = provider {
        let prefix = pinned.split("/").first() ?? ""
        let qualified = pinned.starts_with("{prefix}/")
            and (prefix.lower() == connection.id.lower() or prefix.lower() == connection.name.lower())
        let model = if qualified {
            pinned.slice(prefix.len() + 1, pinned.len()).trim()
        } else { pinned }
        if model != "" { model } else { connection.default_model ?? "" }
    } else { pinned }
}

fn active_model_display(ag: workspace.Agent) -> Text {
    let active_provider = model_provider(ag, models.models.providers.filter(x -> offers_models(x)))
    let active_model = pinned_or_default(ag, active_provider)
    model_display(active_provider, active_model)
}

fn model_display(connection: Option<models.ProviderView>, model: Text) -> Text {
    if let provider = connection {
        let entry = provider.models.find(m -> m.id == model or m.label == model)
        entry?.label ?? model
    } else { model }
}

/// The model and reasoning effort pickers shared by Assistant's composers.
view model_controls(ag: workspace.Agent, place: State<Text>) {
    state refresh_note: Text = ""
    let p = models.models
    let offered = p.providers.filter(x -> offers_models(x))
    let active_provider = model_provider(ag, offered)
    let active_model = pinned_or_default(ag, active_provider)
    let active_entry = if let provider = active_provider {
        provider.models.find(m -> m.id == active_model or m.label == active_model)
    } else { .none }
    let label = active_entry?.label ?? active_model
    ui.PopoverButton(
        if label != "" { label } else { std.say("Model") },
        icon: if active_provider?.icon != .none { active_provider?.icon } else { .sparkles },
        role: .bar,
        side: .above,
    ) {
        stack(gap: .tight) {
            if refresh_note != "" {
                ui.Text(refresh_note, role: .caption, secondary: true)
            }
            ui.Scroll(max: 17rem) {
                stack(gap: .related) {
                    for provider in offered {
                        let chat_models = if provider.models.any(m -> m.tool_calling) {
                            provider.models.filter(m -> m.tool_calling)
                        } else { provider.models }
                        stack(gap: .tight) {
                            row(gap: .related, align: .center) {
                                if provider.icon != .none {
                                    ui.Icon(provider.icon)
                                }
                                ui.Text(provider.name, role: .label, lines: 1, truncate, fill)
                            }
                            if not chat_models.is_empty() {
                                for m in chat_models {
                                    let current = active_provider?.id == .some(provider.id)
                                        and (active_model == m.id or active_model == m.label)
                                    ui.ListRow(
                                        m.label,
                                        secondary: model_subtitle(m),
                                        selected: current,
                                        wrap_title: true,
                                    ) {
                                        trailing: {
                                            if current {
                                                ui.Icon(.check, size: .small)
                                            }
                                        }
                                        on activate: if ag.model != .none {
                                            models
                                                .set_default(
                                                    provider: provider.id,
                                                    model: m.id,
                                                )
                                                .then(
                                                    workspace.set_agent_model(
                                                        workspace.agents,
                                                        agent: ag.id,
                                                        model: .none,
                                                    ),
                                                )
                                                .then(
                                                    set(refresh_note, ""),
                                                )
                                        } else {
                                            models
                                                .set_default(
                                                    provider: provider.id,
                                                    model: m.id,
                                                )
                                                .then(
                                                    set(refresh_note, ""),
                                                )
                                        }
                                    }
                                }
                            } else {
                                ui.ListRow(
                                    std.say("Load models"),
                                    secondary: std.say("Fetch live catalog from {provider.name}"),
                                    icon: .refresh,
                                ) {
                                    on activate: {
                                        let listed = models.refresh_models(provider: provider.id)
                                        set(
                                            refresh_note,
                                            if listed.problem != .none {
                                                std.say(
                                                    "Couldn't refresh models for {provider.name}",
                                                )
                                            } else { "" },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            ui.Rule()
            row(gap: .tight, align: .center, wrap: true) {
                if let provider = active_provider {
                    if not provider.models.is_empty() {
                        ui.Button(
                            std.say("Refresh models"),
                            icon: .refresh,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: {
                                let listed = models.refresh_models(provider: provider.id)
                                set(
                                    refresh_note,
                                    if listed.problem != .none {
                                        std.say("Couldn't refresh models for {provider.name}")
                                    } else { "" },
                                )
                            }
                        }
                    }
                }
                ui.Button("Models & API keys", icon: .key, role: .plain, size: .small) {
                    on press: set(place, "/models")
                }
            }
        }
    }
    if let provider = active_provider {
        let listed_reasoning = active_entry?.supported_reasoning ?? []
        let supported = if not listed_reasoning.is_empty() {
            listed_reasoning
        } else { ["low", "medium", "high"] }
        let model_default: Option<Text> = active_entry?.default_reasoning
        if not supported.is_empty() {
            let chosen_effort: Option<Text> = if let r = provider.reasoning {
                if supported.any(x -> x == r) { .some(r) } else { .none }
            } else { .none }
            let default_level = model_default ?? ""
            let effective_effort = chosen_effort ?? default_level
            let effort_name = effort_label(.some(effective_effort))
            ui.PopoverButton(
                std.say("Effort: {effort_name}"),
                icon_only: effective_effort == "" or space.width < 23.0,
                icon: .sliders_horizontal,
                role: .bar,
                side: .above,
            ) {
                stack(gap: .tight) {
                    if not supported.any(x -> x == default_level) {
                        ui.ListRow(
                            effort_label(.none),
                            secondary: effort_description(.none),
                            selected: chosen_effort == .none,
                        ) {
                            on activate: models.set_reasoning(provider: provider.id, effort: .none)
                        }
                    }
                    for level in supported {
                        let is_default = default_level != "" and level == default_level
                        let base_label = effort_label(.some(level))
                        let row_label = if is_default {
                            std.say("{base_label} (Default)")
                        } else { base_label }
                        ui.ListRow(
                            row_label,
                            secondary: effort_description(.some(level)),
                            selected: effective_effort == level,
                        ) {
                            on activate: models.set_reasoning(
                                provider: provider.id,
                                effort: if is_default { .none } else { .some(level) },
                            )
                        }
                    }
                }
            }
        }
    }
}

fn effort_label(effort: Option<Text>) -> Text {
    let level = effort ?? ""
    if level == "none" {
        std.say("None")
    } else if level == "minimal" {
        std.say("Minimal")
    } else if level == "low" {
        std.say("Low")
    } else if level == "medium" {
        std.say("Medium")
    } else if level == "high" {
        std.say("High")
    } else if level == "xhigh" { std.say("Extra high") } else { std.say("Default") }
}

fn effort_description(effort: Option<Text>) -> Text {
    let level = effort ?? ""
    if level == "none" {
        std.say("Fastest, no extended reasoning")
    } else if level == "minimal" {
        std.say("Brief check before answering")
    } else if level == "low" {
        std.say("Quick reasoning")
    } else if level == "medium" {
        std.say("Balanced depth and speed")
    } else if level == "high" {
        std.say("Deep multi-step reasoning")
    } else if level == "xhigh" {
        std.say("Maximum reasoning effort")
    } else { std.say("Provider default") }
}

/// Canonical model identifier for handoff detection across consecutive assistant turns.
fn turn_model_key(t: host.Invoked) -> Text {
    let model = t.model.trim()
    if model == "" { "" } else if t.provider != "" { "{t.provider}/{model}" } else { model }
}

/// Human-friendly model label for a turn's `(provider, model)` pair.
fn friendly_model_name(provider_id: Text, model_id: Text) -> Text {
    let clean = model_id.trim()
    if clean == "" {
        return ""
    }
    let providers = models.models.providers
    let found = if provider_id != "" {
        providers.find(p -> p.id == provider_id or p.name == provider_id)
    } else { .none }
    if let provider = found {
        if let entry = provider.models.find(m -> m.id == clean or m.label == clean) {
            return entry.label
        }
    }
    if let any_provider = providers.find(p -> p.models.any(m -> m.id == clean or m.label == clean)) {
        if let entry = any_provider.models.find(m -> m.id == clean or m.label == clean) {
            return entry.label
        }
    }
    clean
}

/// Look back at most six messages for a model change at the start of a turn.
fn previous_assistant_model(said: List<chat.Message>, m: chat.Message, idx: Int) -> Text {
    for step in [1, 2, 3, 4, 5, 6] {
        if idx >= step {
            if let prev = said.at(idx - step) {
                if prev.turn != "" and prev.turn != m.turn {
                    if let t = invoked(prev.turn) {
                        let key = turn_model_key(t)
                        if key != "" {
                            return key
                        }
                    }
                }
            }
        }
    }
    ""
}

/// Active assistant turn in `said` (same-module O(1) tail scan so `Collection<Message>` is never
/// materialized across a cross-package argument list on 100k-message conversations).
fn active_turn(said: List<chat.Message>) -> Option<host.Invoked> {
    let n = said.len()
    for offset in [
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
        17,
        18,
        19,
        20,
        21,
        22,
        23,
        24,
    ] {
        if n >= offset {
            if let m = said.at(n - offset) {
                if m.turn != "" {
                    if let t = invoked(m.turn) {
                        if t.state == "running" or t.state == "waiting" {
                            return .some(t)
                        }
                    }
                }
            }
        }
    }
    .none
}

/// Most recent failed or stopped assistant turn at the tail of `said` (stopping as soon as a
/// newer user prompt or a successful turn is encountered, bounded O(1) tail scan).
fn last_failed_turn(said: List<chat.Message>) -> Option<host.Invoked> {
    let n = said.len()
    for offset in [1, 2, 3, 4, 5, 6, 7, 8] {
        if n >= offset {
            if let m = said.at(n - offset) {
                if m.turn == "" {
                    return .none
                }
                if let t = invoked(m.turn) {
                    if t.state == "failed" or t.state == "cancelled" {
                        return .some(t)
                    }
                    if t.state == "ended" or t.state == "running" or t.state == "waiting" {
                        return .none
                    }
                }
            }
        }
    }
    .none
}

/// The last 32 messages may include several parts of one answer. Read
/// each invocation once, even when another agent replied between parts.
fn recent_turns(said: List<chat.Message>) -> List<host.Invoked> {
    let n = said.len()
    let seen: List<Text> = []
    let recent: List<host.Invoked> = []
    for offset in [
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
        17,
        18,
        19,
        20,
        21,
        22,
        23,
        24,
        25,
        26,
        27,
        28,
        29,
        30,
        31,
        32,
    ] {
        if n >= offset {
            if let m = said.at(n - offset) {
                if m.turn != "" and not seen.contains(m.turn) {
                    seen = seen + [m.turn]
                    if let t = invoked(m.turn) {
                        recent = recent + [t]
                    }
                }
            }
        }
    }
    recent
}

view model_management(a: Assistant, p: models.ModelProviders) {
    state sign_in: Text = ""
    state key_for: Text = ""
    state key: Text = ""
    state feedback: Text = ""
    ui.Scroll {
        stack(gap: .group, padding: .group) {
            if feedback != "" {
                ui.Text(feedback, role: .caption)
            }
            if not p.providers.is_empty() {
                ui.Section("Providers") {
                    for provider in p.providers {
                        let acct = (provider.account ?? "").trim()
                        let def = (provider.default_model ?? "").trim()
                        let prov_secondary = if not provider.configured
                            and not provider.keyless_local {
                            std.say("Not connected")
                        } else if acct != "" and def != "" {
                            "{acct} · {def}"
                        } else if def != "" { def } else { acct }
                        ui.ListRow(
                            provider.name,
                            secondary: prov_secondary,
                            icon: if provider.icon != .none {
                                provider.icon
                            } else if provider.signs_in { .fingerprint } else { .cloud },
                        ) {
                            trailing: {
                                row(gap: .tight, align: .center) {
                                    if provider.configured {
                                        ui.Toggle(
                                            shown: provider.enabled,
                                            label: "Enable {provider.name}",
                                        ) {
                                            on check(enabled): models.set_enabled(
                                                provider: provider.id,
                                                enabled: enabled,
                                            )
                                        }
                                    } else {
                                        ui.Badge("Not connected", tone: .warning)
                                    }
                                    ui.MenuButton(
                                        "Manage {provider.name}",
                                        icon: .more_horizontal,
                                        icon_only: true,
                                    ) {
                                        if not provider.signs_in {
                                            ui.MenuItem("Set API key", icon: .key) {
                                                on choose: set(key, "")
                                                    .then(
                                                        set(key_for, provider.id),
                                                    )
                                            }
                                        }
                                        ui.MenuItem("Refresh models", icon: .refresh) {
                                            on choose: {
                                                let listed = models.refresh_models(
                                                    provider: provider.id,
                                                )
                                                set(
                                                    feedback,
                                                    if listed.problem != .none {
                                                        std.say(
                                                            "Couldn't refresh models for {provider.name}",
                                                        )
                                                    } else { "" },
                                                )
                                            }
                                        }
                                        ui.MenuItem("Remove", icon: .trash, destructive: true) {
                                            on choose: models
                                                .remove_provider(
                                                    provider: provider.id,
                                                )
                                                .then(
                                                    set(key, ""),
                                                )
                                                .then(
                                                    set(key_for, ""),
                                                )
                                        }
                                    }
                                }
                            }
                        }
                        if not provider.signs_in
                            and (key_for == provider.id or needs_key(provider) and key_for == "") {
                            if key_for == provider.id {
                                provider_key(provider, key, key_for)
                            } else {
                                ui.Button(
                                    "Set API key for {provider.name}",
                                    icon: .key,
                                    role: .plain,
                                    size: .small,
                                ) {
                                    on press: set(key_for, provider.id)
                                }
                            }
                        }
                    }
                }
            }
            ui.Section("Connect a provider") {
                setup(p, sign_in)
            }
        }
    }
}

view provider_key(provider: models.ProviderView, key: State<Text>, key_for: State<Text>) {
    let save = models
        .set_key(provider: provider.id, key: key)
        .then(set(key, ""))
        .then(set(key_for, ""))
    row(gap: .related, align: .center, wrap: true) {
        ui.TextInput(bind: key, placeholder: "Your {provider.name} API key", secret: true, fill) {
            on submit: if key.trim() != "" { save } else { set(key, "") }
        }
        ui.Button(
            "Save key",
            role: .primary,
            size: .small,
            enabled: key.trim() != "",
            description: "Enter an API key first",
        ) {
            on press: save
        }
        ui.Button("Cancel", size: .small, role: .plain) {
            on press: set(key, "").then(set(key_for, ""))
        }
    }
}

/// Copies a one-time sign-in code to the clipboard.
action copy_sign_in_code(code: Text) uses clipboard (icon: .copy, label: "Copy code") {
    clipboard.copy(code)
}

/// The picker owns its temporary connection fields. Closing it leaves the
/// question behind it untouched. Settings shows the same steps inline.
template view setup_frame(
    sign_in: State<Text>,
    close: Option<Action>,
    reset: Action,
    content: View,
) {
    if let leave = close {
        let finish = reset.then(leave)
        let cancel = models.cancel_sign_in(signIn: sign_in).then(set(sign_in, ""))
        ui.ModalDialog(
            title: if sign_in != "" {
                std.say("Finish signing in")
            } else { std.say("Connect a model") },
            open: true,
            secondary: if sign_in != "" { std.say("Cancel") } else { std.say("Close") },
        ) {
            on act_secondary: if sign_in != "" { cancel.then(reset) } else { finish }
            on dismiss: if sign_in != "" { cancel.then(finish) } else { finish }
            stack(gap: .related, align: .stretch) {
                content
            }
        }
    } else {
        content
    }
}

/// Setting up the model the assistant answers with, in the window itself: signing in to an account
/// the person already pays for, or keeping an API key. Everything is kept where Settings keeps it,
/// through the same actions, and Settings has every other choice.
view setup(p: models.ModelProviders, sign_in: State<Text>, close: Option<Action> = .none) {
    let onboarding = close != .none
    state check_number: Int = 0
    state sign_in_code: Text = ""
    state sign_in_page: Text = ""
    state key: Text = ""
    state note: Text = ""
    // Pin a resumed connection by id. A new reading must never move a
    // partially typed credential to the next unfinished provider.
    let unfinished = p.providers.filter(x -> onboarding and needs_key(x))
    state resume: Text = p.providers.find(x -> close != .none and needs_key(x))?.id ?? ""
    state preset_id: Text = ""
    state preset_name: Text = ""
    let existing = unfinished.find(x -> x.id == resume)
    let entering = existing != .none or preset_id != ""
    let clear_key = set(key, "")
        .then(set(note, ""))
        .then(set(resume, ""))
        .then(set(preset_id, ""))
        .then(set(preset_name, ""))
    // Move between steps once. Typing a key or checking a pending sign-in
    // must leave focus and the current controls in place.
    let setup_step = if sign_in != "" { "sign-in" } else if entering { "key" } else { "choose" }
    let reset = clear_key.then(set(sign_in_code, "")).then(set(sign_in_page, ""))
    setup_frame(sign_in, close, reset) {
        ui.Swapped(shown: setup_step, motion: .brisk) {
            stack(gap: .related, align: if sign_in != "" { .center } else { .stretch }) {
                if note != "" and (not entering or key.trim() == "") {
                    ui.Text(note, role: .caption)
                }
                if sign_in != "" {
                    stack(gap: .related, align: .center, max: 26rem) {
                        ui.Timer(after: 0.1, restart: "{sign_in}:{check_number}") {
                            on tick: {
                                let status = models.wait_sign_in(signIn: sign_in)
                                match status {
                                    .waiting => set(check_number, check_number + 1),
                                    .done(provider) => set(sign_in, "")
                                        .then(
                                            set(sign_in_code, ""),
                                        )
                                        .then(
                                            set(sign_in_page, ""),
                                        )
                                        .then(set(note, "")),
                                    .failed(reason) => set(sign_in, "")
                                        .then(
                                            set(sign_in_code, ""),
                                        )
                                        .then(
                                            set(sign_in_page, ""),
                                        )
                                        .then(
                                            set(
                                                note,
                                                std.say("Sign-in didn’t finish. Try again."),
                                            ),
                                        ),
                                }
                            }
                        }
                        if sign_in_code != "" {
                            ui.Text("Enter this code on the sign-in page:", secondary: true)
                            row(gap: .group, align: .center, wrap: true) {
                                ui.Text(sign_in_code, role: .heading)
                                ui.Button("Copy code", icon: .copy) {
                                    on press: copy_sign_in_code(sign_in_code)
                                }
                            }
                        } else {
                            ui.Text("Continue in the ChatGPT tab.", secondary: true)
                        }
                        row(gap: .related, align: .center, wrap: true) {
                            if sign_in_page != "" {
                                ui.Link(sign_in_page, label: "Open sign-in page")
                            }
                            if not onboarding {
                                ui.Button("Cancel", role: .plain) {
                                    on press: models
                                        .cancel_sign_in(
                                            signIn: sign_in,
                                        )
                                        .then(
                                            set(sign_in, ""),
                                        )
                                        .then(
                                            set(sign_in_code, ""),
                                        )
                                        .then(
                                            set(sign_in_page, ""),
                                        )
                                        .then(set(note, ""))
                                }
                            }
                        }
                    }
                } else if entering {
                    let name = existing?.name ?? preset_name
                    row(distribute: .center) {
                        stack(gap: .related, align: .stretch, max: 26rem, fill) {
                            row(gap: .related, align: .center) {
                                if let provider = existing {
                                    ui.Icon(
                                        if provider.icon != .none { provider.icon } else { .key },
                                        secondary: provider.icon == .none,
                                    )
                                } else if preset_id == "anthropic" {
                                    ui.Icon(.claude)
                                } else if preset_id == "gemini" {
                                    ui.Icon(.gemini)
                                } else if let preset = p.presets.find(x -> x.preset == preset_id) {
                                    ui.Icon(if preset.icon != .none { preset.icon } else { .key })
                                } else {
                                    ui.Icon(.key, secondary: true)
                                }
                                ui.Text(name, role: .heading, lines: 2, truncate, fill)
                            }
                            if let provider = existing {
                                if provider.endpoint != "" {
                                    ui.Text(provider.endpoint, role: .caption, secondary: true)
                                }
                            }
                            let connect: Action = {
                                let added = models.add_preset(preset: preset_id)
                                set(resume, added.id)
                                    .then(set(preset_id, ""))
                                    .then(
                                        models.set_key(provider: added.id, key: key),
                                    )
                                    .then(clear_key)
                            }
                            let save = if key.trim() == "" {
                                set(note, std.say("Enter an API key first"))
                            } else if let provider = existing {
                                models.set_key(provider: provider.id, key: key).then(clear_key)
                            } else { connect }
                            ui.TextInput(
                                bind: key,
                                placeholder: "Your {name} API key",
                                secret: true,
                                autofocus: true,
                                submit_label: "Use this key",
                                invalid: note != "" and key.trim() == "",
                            ) {
                                on submit: save
                            }
                            ui.Button(
                                "Use this key",
                                role: .primary,
                                enabled: key.trim() != "",
                                description: "Enter an API key first",
                                fill,
                            ) {
                                on press: save
                            }
                            ui.Button("Choose another way", icon: .arrow_left, role: .plain, fill) {
                                on press: clear_key
                            }
                        }
                    }
                } else {
                    row(distribute: .center) {
                        stack(gap: .related, align: .stretch, max: 34rem, fill) {
                            for provider in unfinished {
                                ui.ListRow(
                                    provider.name,
                                    icon: if provider.icon != .none {
                                        provider.icon
                                    } else { .key },
                                    secondary: provider.endpoint,
                                    value: "Resume",
                                    disclosure: true,
                                    wrap_title: true,
                                ) {
                                    on activate: clear_key.then(set(resume, provider.id))
                                }
                            }
                            ui.ListRow(
                                "ChatGPT",
                                icon: .openai,
                                value: "Sign in",
                                disclosure: true,
                                wrap_title: true,
                            ) {
                                on activate: {
                                    let step = models.begin_sign_in(using: .subscription)
                                    set(sign_in, step.sign_in)
                                        .then(
                                            set(sign_in_code, step.code),
                                        )
                                        .then(
                                            set(sign_in_page, step.page),
                                        )
                                        .then(set(note, ""))
                                }
                            }
                            ui.ListRow(
                                "GitHub Copilot",
                                icon: .github_copilot,
                                value: "Sign in",
                                disclosure: true,
                                wrap_title: true,
                            ) {
                                on activate: {
                                    let step = models.begin_sign_in(service: "github-copilot")
                                    set(sign_in, step.sign_in)
                                        .then(
                                            set(sign_in_code, step.code),
                                        )
                                        .then(
                                            set(sign_in_page, step.page),
                                        )
                                        .then(set(note, ""))
                                }
                            }
                            ui.ListRow(
                                "Claude",
                                icon: .claude,
                                value: "API key",
                                disclosure: true,
                                wrap_title: true,
                            ) {
                                on activate: if onboarding {
                                    clear_key
                                        .then(
                                            set(preset_id, "anthropic"),
                                        )
                                        .then(
                                            set(preset_name, std.say("Claude")),
                                        )
                                } else {
                                    models.add_preset(preset: "anthropic").then(set(note, ""))
                                }
                            }
                            ui.ListRow(
                                "Gemini",
                                icon: .gemini,
                                value: "API key",
                                disclosure: true,
                                wrap_title: true,
                            ) {
                                on activate: if onboarding {
                                    clear_key
                                        .then(
                                            set(preset_id, "gemini"),
                                        )
                                        .then(
                                            set(preset_name, std.say("Gemini")),
                                        )
                                } else {
                                    models.add_preset(preset: "gemini").then(set(note, ""))
                                }
                            }
                            let others = p.presets.filter(
                                x -> x.preset != "anthropic" and x.preset != "gemini",
                            )
                            if not others.is_empty() {
                                ui.MenuButton("Other provider or API key", icon: .key) {
                                    for preset in others {
                                        ui.MenuItem(preset.name, icon: preset.icon) {
                                            on choose: if onboarding {
                                                clear_key
                                                    .then(
                                                        set(preset_id, preset.preset),
                                                    )
                                                    .then(
                                                        set(preset_name, preset.name),
                                                    )
                                            } else {
                                                models
                                                    .add_preset(
                                                        preset: preset.preset,
                                                    )
                                                    .then(
                                                        set(note, ""),
                                                    )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Whether a sub-agent is currently working or waiting for the person.
fn is_sub_active(s: workspace.Agent) -> Bool {
    match s.sub {
        .some(sub) => sub.stands == .working or sub.stands == .needs_person,
        .none => false,
    }
}

/// Sort key for ordering assistant threads by most recent message (falling back to thread creation).
fn thread_recency_key(t: chat.Thread) -> Text {
    if let last = t.messages.last() {
        if let made = created(last) {
            return "{made.at}"
        }
    }
    if let made = created(t) { "{made.at}" } else { "" }
}

/// Only successful or undone steps can be tucked away during a live turn.
fn is_step_done(s: host.Invoked) -> Bool {
    s.state == "ended" or s.state == "undone"
}

/// A broker can count every revealed result as a change. Only label it an
/// edit when the record supplies edit evidence beyond those results.
fn standing_edit(s: host.Invoked) -> Bool {
    s.state != "undone"
        and (s.undoable or s.changes > s.undone and (s.summary != "" or s.changes > s.made.count()))
}

fn turn_edits(t: host.Invoked) -> List<host.Invoked> {
    if t.state == "undone" {
        return []
    }
    let steps = t.calls.flat_map(
        c -> match invoked(c) {
            .some(s) => if standing_edit(s) { [s] } else { [] },
            .none => [],
        },
    )
    // A turn can own Undo for its steps without adding an edit of its own.
    if standing_edit(t) and (t.changes > 0 or steps.is_empty()) { [t] + steps } else { steps }
}

/// The summary names only the newest change. Never use that one label to
/// describe a batch, or offer a single step's Undo for the entire batch.
view change_summary(t: host.Invoked, edits: List<host.Invoked>) {
    let edited_count = edits.map(s -> s.changes - s.undone).sum()
    let single: Option<host.Invoked> = if edits.count() == 1 { edits.first() } else { .none }
    let label = if let s = single {
        if edited_count > 1 or s.undone > 0 {
            ""
        } else if s.summary.trim() != "" {
            s.summary.trim()
        } else if s.made.is_empty() and s.record != t.record and s.state == "ended" {
            s.title.trim()
        } else { "" }
    } else { "" }
    let undo: Option<host.Invoked> = if t.undoable { .some(t) } else { single }
    row(gap: .tight, align: .center) {
        ui.Icon(.pencil, size: .small, tone: .info)
        ui.Text(
            if label != "" {
                label
            } else if edited_count == 1 {
                "1 workspace change"
            } else if edited_count > 1 {
                "{edited_count} workspace changes"
            } else { "Workspace updated" },
            role: .caption,
            secondary: true,
            fill: 1.0,
        )
        if let edit = undo {
            if edit.undoable {
                ui.Button("Undo", icon: .undo_2, size: .small, role: .plain) {
                    on press: host.undo(edit.record)
                }
            }
        }
    }
}

/// Concise header line for a turn's disclosure row.
fn turn_header(t: host.Invoked, steps: Int) -> Text {
    let lead = if t.state == "failed" {
        std.say("Failed")
    } else if t.state == "cancelled" {
        std.say("Stopped")
    } else if steps == 1 {
        std.say("1 step")
    } else if steps > 1 { std.say("{steps} steps") } else { turn_state_label(t.state) }
    let model = friendly_model_name(t.provider, t.model)
    let heading = if model != "" { "{lead} · {model}" } else { lead }
    if t.duration_ms > 0 {
        "{heading} · {chat.format_duration(t.duration_ms)}"
    } else { heading }
}

/// Some providers report the input and output counts without a total.
fn turn_tokens(t: host.Invoked) -> Int {
    if t.tokens > 0 { t.tokens } else { t.input_tokens + t.output_tokens }
}

/// Compact token counter (`420`, `1.8k`, `1.2M`).
fn format_token_count(count: Int) -> Text {
    if count >= 1000000 {
        let whole = count / 1000000
        let tenths = (count - whole * 1000000) / 100000
        if tenths == 0 { "{whole}M" } else { "{whole}.{tenths}M" }
    } else if count >= 1000 {
        let whole = count / 1000
        let tenths = (count - whole * 1000) / 100
        if tenths == 0 { "{whole}k" } else { "{whole}.{tenths}k" }
    } else { "{count}" }
}

/// Keep each count with its label as the available width changes.
view usage_facts(total: Int, input: Int, output: Int, cost: Float) {
    row(gap: .related, align: .center, wrap: true) {
        if total > 0 {
            ui.Text("{format_token_count(total)} tokens", role: .caption, secondary: true)
        }
        if input > 0 and output > 0 {
            ui.Text("{format_token_count(input)} input", role: .caption, secondary: true)
            ui.Text("{format_token_count(output)} output", role: .caption, secondary: true)
        }
        if cost > 0.0 {
            ui.Text("${cost.round(4)}", role: .caption, secondary: true)
        }
    }
}

/// The live activity heading also opens the steps that have finished.
fn turn_progress_label(t: host.Invoked, finished: Int, total: Int, inline_approval: Bool) -> Text {
    if t.state == "running" and finished >= total {
        std.say("Finishing up…")
    } else if t.state == "running" and finished == 0 {
        std.say("Running step {finished + 1} of {total}")
    } else if t.state == "waiting" and (not inline_approval or finished == 0) {
        std.say("Waiting for your approval")
    } else if t.state == "failed" {
        std.say("Stopped with an error")
    } else if t.state == "cancelled" {
        std.say("Stopped")
    } else {
        std.say("Completed {finished} of {total} steps")
    }
}

/// Human-readable label for an invocation state.
fn turn_state_label(state: Text) -> Text {
    if state == "running" {
        std.say("Working…")
    } else if state == "waiting" {
        std.say("Waiting for your answer")
    } else if state == "failed" {
        std.say("Failed")
    } else if state == "cancelled" {
        std.say("Stopped")
    } else if state == "undone" { std.say("Undone") } else { std.say("Done") }
}
