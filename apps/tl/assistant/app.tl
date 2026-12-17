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
    icon: .plus,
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
) (icon: .send, label: "Ask in chat") {
    require not body.is_empty() "Type a message first"
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    if thread.messages.is_empty() and thread.name == std.say("New chat") {
        let titled = auto_thread_title(body.text)
        if titled != "" { chat.rename_thread(thread, titled) }
    }
    chat.send_with_files(chat.conversations, thread, body, reply_to: reply_to)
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
action start_sub_agent(a: Assistant, job: Text) (
    icon: .plus,
    label: "Start a sub-agent",
    key: "Ctrl+Shift+N",
) {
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
action make_assistant(a: Assistant) (icon: .bot, label: "Set up the assistant") {
    chat.create_assistant(chat.conversations, workspace.agents)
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

/// Whether the workspace has a model its agents can answer with: a provider it offers them that
/// has its key or its sign-in.
fn has_model(p: models.ModelProviders) -> Bool {
    p.providers.any(x -> x.enabled and x.configured)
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

/// Depth of `candidate` under `root_id` (1 for direct sub-agents, 2 for sub-agents of sub-agents,
/// etc.), bounded to 8 hops so parents always precede children in [`all_subs_of`].
fn sub_depth_from(
    agents: List<workspace.Agent>,
    root_id: Text,
    candidate: workspace.Agent,
    remaining: Int,
) -> Int {
    if remaining <= 0 {
        return 8
    }
    let parent_id = match candidate.sub {
        .none => "",
        .some(s) => s.started_by,
    }
    if parent_id == "" or parent_id == root_id {
        return 1
    }
    if let parent = agents.find(x -> x.id == parent_id) {
        1 + sub_depth_from(agents, root_id, parent, remaining - 1)
    } else {
        match candidate.sub {
            .some(s) => if s.depth > 0 { s.depth } else { 1 },
            .none => 1,
        }
    }
}

/// Every sub-agent started by `root` or by any of its sub-agents, ordered by hierarchy depth and
/// creation time so `NavItem(parent: ...)` builds the full multi-level tree cleanly.
fn all_subs_of(roster: workspace.WorkspaceAgent, root: workspace.Agent) -> List<workspace.Agent> {
    roster.agents
        .filter(a -> descends_from(roster.agents, root.id, a))
        .sort_by(
            a -> sub_depth_from(roster.agents, root.id, a, 8) * 1000000000000 + a.created_at,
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

/// The window: setting up a model while the workspace has none, making the assistant while it has
/// none, and the full Assistant workspace (main chat, sub-agents, skills, and supervision) once
/// it has.
view window(a: Assistant) {
    let p = models.models
    if not has_model(p) {
        ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
            content: {
                ui.Scroll(fill_height: true) {
                    setup(a, p)
                }
            }
        }
    } else {
        std.readable(of: workspace.agents, message: "The workspace's agents could not be read") {
            match main_assistant(workspace.agents) {
                .none => ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
                    content: {
                        making(a)
                    }
                },
                .some(ag) => match chat.agent_member(ag) {
                    .none => ui.NavShell(
                        content_kind: .page,
                        title: std.say("Assistant"),
                    ) {
                        content: {
                            if let why = unreadable(workspace.members) {
                                std.unreadable_row(
                                    "The workspace's agents could not be read",
                                    why,
                                )
                            } else {
                                ui.EmptyState(
                                    "{ag.name} is unavailable",
                                    icon: .bot,
                                )
                            }
                        }
                    },
                    .some(who) => workspace_view(a, ag, who),
                },
            }
        }
    }
}

/// A task starts its own agent turn. Reuse Tasks' entry and live list so that an
/// assignment made elsewhere and one made here have the same controls and history.
view assigned_work(a: Assistant, ag: workspace.Agent, who: Actor) {
    on show(t: tasks.Task): open(t, view: tasks.task_page)
    std.readable(of: tasks.tasks, message: "Assigned tasks could not be read") {
        let assigned = tasks.tasks.items.filter(
            t -> t.assignee == .some(who) and not tasks.closed(t.status),
        )
        ui.Docked {
            foot: {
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
            if ag.state != .paused and not tasks.tasks.items.any(t -> t.assignee == .some(who)) {
                let title = std.say("Draft a Tilo setup checklist")
                let plan = std.say(
                    "Show me how to back up my identity, check who can see imported files, connect accounts and add another device. Leave files and settings unchanged.",
                )
                ui.EmptyState(
                    title,
                    icon: .list_checks,
                    message: plan,
                    action: "Assign checklist in this workspace",
                ) {
                    on act: tasks.new_task(
                        tasks.tasks,
                        assignee: .some(who),
                        title: title,
                        notes: RichText(plan),
                    )
                }
            } else if assigned.is_empty() {
                ui.EmptyState(
                    "No open tasks",
                    icon: .list_checks,
                    message: "Assign a task below and {ag.name} will pick it up and track progress here.",
                )
            } else {
                ui.VirtualList {
                    for t in assigned {
                        ui.ListItem(item: t) {
                            tasks.task_row(t, .none, false, t.parent, false)
                        }
                    }
                }
            }
        }
    }
}

/// The ready Assistant workspace: sidebar for the main conversation, sub-agents, skills and
/// supervision, with the active pane beside it.
view workspace_view(a: Assistant, ag: workspace.Agent, who: Actor) {
    state place: Text = "/chat"
    state selected_skill: Option<chat.Skill> = .none
    state main_draft: RichText = RichText("")
    state thread_draft: RichText = RichText("")
    state draft_thread: Text = ""
    state renaming_thread: Option<chat.Thread> = .none
    state rename_draft: Text = ""
    state show_archived: Bool = false
    state inspector_open: Bool = true
    state quick_task: Text = ""
    on show work "Assigned work": set(place, "/work")
    on show main_chat "Main chat": set(place, "/chat")
    on show sub_agents "Sub-agents": set(place, "/sub-agents")
    on show start_sub_agent "Start a sub-agent": set(place, "/start-sub-agent")
    on show skills "Skills": set(place, "/skills")
    on show supervision "Supervision": set(place, "/supervision")
    on show models_and_keys "Models & keys": set(place, "/models")
    on show(s: chat.Skill): set(selected_skill, s).then(set(place, "/skills"))
    on show(t: chat.Thread): set(thread_draft, RichText(""))
        .then(set(draft_thread, "/thread/{t.id()}"))
        .then(set(place, "/thread/{t.id()}"))
    let subs = all_subs_of(workspace.agents, ag)
    let active_subs = subs.filter(s -> is_sub_active(s)).count()
    let skill_count = chat.conversations.skills.count()
    let open_tasks = tasks.tasks.items
        .filter(t -> t.assignee == .some(who) and not tasks.closed(t.status))
        .count()
    let direct = conversation_with(invoker.principal(), who)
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
        } else if let t = archived_thread { t.name } else { std.say("Ask a question") },
        sidebar_title: std.say("Assistant"),
    ) {
        actions: {
            if in_chat {
                ui.Button("New chat", icon: .plus, icon_only: true, role: .plain, key: "Ctrl+N") {
                    on press: {
                        let t = new_chat(a)
                        let path = "/thread/{t.id()}"
                        set(thread_draft, RichText(""))
                            .then(set(draft_thread, path))
                            .then(set(renaming_thread, .none))
                            .then(set(place, path))
                    }
                }
                if let t = thread {
                    ui.MenuButton("Chat actions", icon: .more_horizontal, icon_only: true) {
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
                                    set(thread_draft, RichText(""))
                                        .then(
                                            set(draft_thread, path),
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
                    ui.MenuButton("Chat actions", icon: .more_horizontal, icon_only: true) {
                        ui.MenuItem(std.say("Restore chat"), icon: .rotate_ccw) {
                            on choose: chat
                                .archive_thread(t, archived: false)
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
                                    set(thread_draft, RichText(""))
                                        .then(
                                            set(draft_thread, path),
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
                    ui.MenuButton("Chat actions", icon: .more_horizontal, icon_only: true) {
                        ui.MenuItem(std.say("New chat"), icon: .plus) {
                            on choose: {
                                let t = new_chat(a)
                                let path = "/thread/{t.id()}"
                                set(thread_draft, RichText(""))
                                    .then(
                                        set(draft_thread, path),
                                    )
                                    .then(
                                        set(renaming_thread, .none),
                                    )
                                    .then(set(place, path))
                            }
                        }
                        if not d.messages.is_empty() {
                            ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                on choose: {
                                    let created = fork_chat(a)
                                    let path = "/thread/{created.id()}"
                                    set(thread_draft, RichText(""))
                                        .then(
                                            set(draft_thread, path),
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
            ui.NavList(
                selected: if place.starts_with("/thread/") and thread == .none
                    or place.starts_with("/archived/") and archived_thread == .none {
                    "/chat"
                } else { place },
            ) {
                ui.NavSection(std.say("Chats"), collapsible: true) {
                    ui.NavItem(
                        "/chat",
                        std.say("Ask a question"),
                        icon: .sparkles,
                        secondary: if ag.state == .paused { std.say("Paused") } else { "" },
                    ) {
                        on select: set(renaming_thread, .none).then(set(place, "/chat"))
                        menu: {
                            ui.MenuItem(std.say("New chat"), icon: .plus) {
                                on choose: {
                                    let t = new_chat(a)
                                    let path = "/thread/{t.id()}"
                                    set(thread_draft, RichText(""))
                                        .then(
                                            set(draft_thread, path),
                                        )
                                        .then(
                                            set(renaming_thread, .none),
                                        )
                                        .then(
                                            set(place, path),
                                        )
                                }
                            }
                            if let d = direct {
                                if not d.messages.is_empty() {
                                    ui.MenuItem(std.say("Fork chat"), icon: .git_branch) {
                                        on choose: {
                                            let created = fork_chat(a)
                                            let path = "/thread/{created.id()}"
                                            set(thread_draft, RichText(""))
                                                .then(
                                                    set(draft_thread, path),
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
                    for s in subs {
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
                                } else if sub.stands == .done { .circle_check } else { .bot },
                                secondary: chat.standing(sub),
                                parent: parent_key,
                            ) {
                                on select: set(renaming_thread, .none).then(set(place, key))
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
                            on select: if draft_thread == path {
                                set(renaming_thread, .none).then(set(place, path))
                            } else {
                                set(thread_draft, RichText(""))
                                    .then(
                                        set(draft_thread, path),
                                    )
                                    .then(
                                        set(renaming_thread, .none),
                                    )
                                    .then(set(place, path))
                            }
                            menu: {
                                ui.MenuItem(std.say("Rename chat"), icon: .pencil) {
                                    on choose: set(rename_draft, t.name)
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
                                            set(thread_draft, RichText(""))
                                                .then(
                                                    set(draft_thread, path),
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
                                            set(place, if place == path { "/chat" } else { place }),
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
                                                    if place == path { "/chat" } else { place },
                                                ),
                                            )
                                    }
                                }
                            }
                        }
                    }
                    ui.NavItem("/new-chat", std.say("New chat"), icon: .plus) {
                        on select: {
                            let t = new_chat(a)
                            let path = "/thread/{t.id()}"
                            set(thread_draft, RichText(""))
                                .then(set(draft_thread, path))
                                .then(set(renaming_thread, .none))
                                .then(set(place, path))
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
                                                set(thread_draft, RichText(""))
                                                    .then(
                                                        set(draft_thread, path),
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
                ui.NavItem(
                    "/work",
                    std.say("Assigned work"),
                    icon: .list_checks,
                    count: open_tasks,
                ) {
                    on select: set(place, "/work")
                }
                ui.NavSection(std.say("Manage"), collapsible: true) {
                    ui.NavItem(
                        "/sub-agents",
                        std.say("Sub-agents"),
                        icon: .users,
                        count: active_subs,
                    ) {
                        on select: set(renaming_thread, .none).then(set(place, "/sub-agents"))
                    }
                    ui.NavItem("/models", std.say("Models & keys"), icon: .key) {
                        on select: set(place, "/models")
                    }
                    ui.NavItem("/skills", std.say("Skills"), icon: .book_open, count: skill_count) {
                        on select: set(place, "/skills").then(set(selected_skill, .none))
                    }
                    ui.NavItem(
                        "/supervision",
                        std.say("Supervision"),
                        icon: .shield,
                        secondary: if ag.state == .paused { std.say("Paused") } else { "" },
                    ) {
                        on select: set(place, "/supervision")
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
                        subs,
                        place,
                        main_draft,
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
                    subs,
                    place,
                    thread_draft,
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
                    subs,
                    place,
                    thread_draft,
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
                    subs,
                    place,
                    main_draft,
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
                        for s in subs.take(10) {
                            if let sub = s.sub {
                                ui.ListRow(
                                    sub.job,
                                    secondary: chat.standing(sub),
                                    icon: if sub.stands == .needs_person {
                                        .hand
                                    } else if sub.stands == .failed {
                                        .triangle_alert
                                    } else if sub.stands == .done { .circle_check } else { .bot },
                                    selected: place == "/sub/{s.id}",
                                    dense: true,
                                ) {
                                    on activate: set(place, "/sub/{s.id}")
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
                if not subs.is_empty() {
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
                        for s in subs.take(4) {
                            if let sub = s.sub {
                                ui.ListRow(
                                    sub.job,
                                    secondary: chat.standing(sub),
                                    icon: if sub.stands == .needs_person {
                                        .hand
                                    } else if sub.stands == .failed {
                                        .triangle_alert
                                    } else if sub.stands == .done { .circle_check } else { .bot },
                                    selected: place == "/sub/{s.id}",
                                    dense: true,
                                ) {
                                    on activate: set(place, "/sub/{s.id}")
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
/// quick inspect/focus, stop, and spawn.
view sub_agents_panel(
    a: Assistant,
    ag: workspace.Agent,
    subs: List<workspace.Agent>,
    place: State<Text>,
) {
    let active_count = subs.filter(s -> is_sub_active(s)).count()
    let waiting_count = subs
        .filter(
            s -> match s.sub {
                .some(sub) => sub.stands == .needs_person,
                .none => false,
            },
        )
        .count()
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, fill) {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Sub-agents", role: .title)
                if active_count > 0 {
                    ui.Badge("{active_count} active", tone: .info)
                }
                if waiting_count > 0 {
                    ui.Badge("{waiting_count} needs you", tone: .warning)
                }
                spacer()
                ui.Button("Start a sub-agent", icon: .plus, role: .primary, size: .small) {
                    on press: set(place, "/start-sub-agent")
                }
            }
            ui.Text(
                "Sub-agents work in parallel on focused jobs and inherit your workspace grants.",
                role: .caption,
                secondary: true,
            )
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
                    for s in subs {
                        if let sub = s.sub {
                            sub_agent_card(a, s, sub, place)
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

/// One sub-agent summary card with live status, role, current step, produced outputs, inspect, and
/// stop controls.
view sub_agent_card(a: Assistant, s: workspace.Agent, sub: workspace.Sub, place: State<Text>) {
    let active = sub.stands == .working or sub.stands == .needs_person
    ui.Card(item: s, title: sub.job) {
        stack(gap: .tight) {
            row(gap: .tight, align: .center, wrap: true) {
                sub_badge(sub)
                ui.Text(s.name, role: .caption)
                if sub.role.trim() != "" {
                    ui.Badge(sub.role, tone: .neutral)
                }
                if sub.kind != "" {
                    ui.Text(sub.kind, role: .caption, secondary: true)
                }
            }
            if sub.line.trim() != "" {
                ui.Text(sub.line, role: .caption, secondary: true)
            }
            produced_items(sub.produced)
            row(gap: .tight, align: .center) {
                ui.Button("Inspect", icon: .arrow_up_right, size: .small, role: .plain) {
                    on press: set(place, "/sub/{s.id}")
                }
                if active {
                    ui.Button("Stop", icon: .square, size: .small, role: .destructive) {
                        on press: stop_sub_agent(a, agent_id: s.id)
                    }
                }
            }
        }
    }
}

/// Starting a sub-agent from Assistant: enter the job, hand it to the assistant, and return to the
/// main conversation where the assistant starts and reports on it.
view start_sub_agent_pane(a: Assistant, ag: workspace.Agent, place: State<Text>) {
    state job: Text = ""
    state trouble: Text = ""
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, fill) {
            row(gap: .tight, align: .center) {
                ui.Button("All sub-agents", icon: .arrow_left, role: .plain, size: .small) {
                    on press: set(trouble, "").then(set(place, "/sub-agents"))
                }
            }
            ui.Text("Start a sub-agent", role: .title)
            ui.Text(
                "{ag.name} starts it in your conversation and reports there, so you follow it where it works.",
                role: .caption,
                secondary: true,
            )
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
            if trouble != "" {
                ui.EmptyState(trouble, icon: .triangle_alert, error: true, inline: true)
            }
            ui.TextInput(bind: job, lines: 3, placeholder: "Describe the task", autofocus: true) {
                on submit: if ag.state == .paused {
                    set(trouble, "Resume your assistant before starting a sub-agent")
                } else if job.trim() == "" {
                    set(trouble, "Say what the job is first")
                } else {
                    start_sub_agent(a, job: job)
                        .then(set(trouble, ""))
                        .then(set(job, ""))
                        .then(set(place, "/chat"))
                }
                on cancel: set(trouble, "").then(set(place, "/sub-agents"))
            }
            row(gap: .related, align: .center) {
                ui.Button(
                    "Start",
                    icon: .plus,
                    role: .primary,
                    enabled: ag.state != .paused,
                    description: "Resume your assistant before starting a sub-agent",
                ) {
                    on press: if ag.state == .paused {
                        set(trouble, "Resume your assistant before starting a sub-agent")
                    } else if job.trim() == "" {
                        set(trouble, "Say what the job is first")
                    } else {
                        start_sub_agent(a, job: job)
                            .then(set(trouble, ""))
                            .then(set(job, ""))
                            .then(set(place, "/chat"))
                    }
                }
                ui.Button("Cancel", role: .plain) {
                    on press: set(trouble, "").then(set(place, "/sub-agents"))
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
    let cost = recent_cost(said)
    let tokens = recent_tokens(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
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
                    s,
                    who,
                    held,
                    .none,
                    typed,
                    "Message {s.name}",
                    if let d = held {
                        chat
                            .send_with_files(
                                chat.conversations,
                                d,
                                typed,
                                reply_to: active_reply,
                            )
                            .then(set(replying, .none))
                    } else {
                        chat
                            .write_to(
                                chat.conversations,
                                who,
                                typed,
                                reply_to: active_reply,
                            )
                            .then(set(replying, .none))
                    },
                    stop,
                    said.last(),
                    turn,
                    cost,
                    tokens,
                    place,
                    pending_scope,
                    pending_timed_out,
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
                            on press: set(place, back_path)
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
                                        } else if ksub.stands == .done {
                                            .circle_check
                                        } else { .bot },
                                    ) {
                                        on activate: set(place, "/sub/{kid.id}")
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
                    a,
                    s,
                    who,
                    held,
                    .none,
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

/// While the workspace has a model and no assistant, as when the model was set up in Settings:
/// the person makes it here, and a try the workspace refused says why with the way to try again.
view making(a: Assistant) {
    let trouble = chat.conversations.assistant_trouble
    if trouble == "" {
        ui.EmptyState(
            "Your assistant is almost ready",
            icon: .sparkles,
            message: "Your workspace has a model to answer with.",
            action: "Set up the assistant",
        ) {
            on act: make_assistant(a)
        } as set_up
    } else {
        ui.EmptyState(
            "Your assistant isn't set up",
            icon: .sparkles,
            message: trouble,
            error: true,
            action: "Try again",
        ) {
            on act: make_assistant(a)
        } as try_again
    }
}

/// The conversation with the assistant `who`: messages with avatars, timestamps, model switches,
/// streaming reasoning, attachments, hover quick actions, de-slopped tool traces, inline thread
/// renaming, and a shared prompt bar with file attach, model/effort pickers, and skills.
view conversation(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    subs: List<workspace.Agent>,
    place: State<Text>,
    typed: State<RichText>,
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
    let cost = recent_cost(said)
    let tokens = recent_tokens(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
    ui.Docked {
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
                        ag,
                        who,
                        held,
                        thread,
                        typed,
                        "Ask your assistant",
                        if let t = thread {
                            ask_in_thread(a, t, typed, reply_to: active_reply)
                                .then(set(replying, .none))
                        } else if let d = held {
                            chat
                                .send_with_files(
                                    chat.conversations,
                                    d,
                                    typed,
                                    reply_to: active_reply,
                                )
                                .then(set(replying, .none))
                        } else {
                            chat
                                .write_to(
                                    chat.conversations,
                                    who,
                                    typed,
                                    reply_to: active_reply,
                                )
                                .then(set(replying, .none))
                        },
                        stop,
                        said.last(),
                        turn,
                        cost,
                        tokens,
                        place,
                        pending_scope,
                        pending_timed_out,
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
            if said.is_empty() {
                welcome(a, thread, subs, place)
            } else {
                transcript(
                    held,
                    thread,
                    said,
                    unseen,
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
                if turn == .none and pending_scope != scope {
                    let prev_label = last_assistant_model_label(said)
                    let next_label = active_agent_model_label(ag)
                    if prev_label != "" and next_label != "" and prev_label != next_label {
                        ui.SectionDivider(std.say("Handover ready: {prev_label} → {next_label}"))
                    }
                }
                working_hint(
                    a,
                    ag,
                    who,
                    held,
                    thread,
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

/// Shared prompt bar for both main Assistant chats and sub-agent chats: reply banner, queued
/// attachment chips, rich composer, file attach, model & effort pickers, quick skill launcher,
/// and session cost.
view composer_bar(
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    typed: State<RichText>,
    placeholder: Text,
    send_action: Action,
    stop: Option<Action>,
    last_msg: Option<chat.Message>,
    turn: Option<host.Invoked>,
    cost: Float,
    tokens: Int,
    place: State<Text>,
    pending_scope: State<Text>,
    pending_timed_out: State<Text>,
    active_reply: Option<chat.Message>,
    replying: State<Option<chat.Message>>,
) {
    let draft: Option<chat.Draft> = if let t = thread {
        chat.draft_for(chat.conversations, t, invoker)
    } else if let d = held {
        chat.draft_for(chat.conversations, d, invoker)
    } else { .none }
    let skills = chat.conversations.skills.filter(s -> s.name.trim() != "")
    stack(gap: .tight) {
        if let r = active_reply {
            std.reply_banner(r, cancel: set(replying, .none))
        }
        if let d = draft {
            if not d.files.is_empty() {
                row(gap: .tight, wrap: true) {
                    for f in d.files {
                        ui.Chip(f.name, icon: .paperclip) {
                            on remove: chat.detach(d, f)
                        }
                    }
                }
            }
        }
        stack(gap: .tight) {
            std.composer(
                typed,
                placeholder,
                send_action.then(set(pending_timed_out, "")).then(set(pending_scope, place)),
                speakers: [who],
                stop: stop,
            )
            row(gap: .tight, align: .center, wrap: true) {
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
                    ui.PopoverButton("Skills", icon: .book_open, side: .above) {
                        stack(gap: .tight) {
                            ui.Scroll(max: 16rem) {
                                stack(gap: .tight) {
                                    for sk in skills {
                                        ui.ListRow(sk.name, icon: .book_open) {
                                            on activate: {
                                                let prefix = std.say("Use the {sk.name} skill: ")
                                                let cur = typed.text.trim()
                                                set(
                                                    typed,
                                                    RichText(
                                                        if cur == "" {
                                                            prefix
                                                        } else { "{prefix}{cur}" },
                                                    ),
                                                )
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
                    let tok_part = if tokens > 0 {
                        "{format_token_count(tokens)} tokens"
                    } else { "" }
                    let cost_part = if cost > 0.0 { "${cost.round(4)}" } else { "" }
                    let sep = if tok_part != "" and cost_part != "" { " · " } else { "" }
                    ui.Text("{tok_part}{sep}{cost_part}", role: .caption, secondary: true)
                }
            }
        }
    }
}

/// Shared virtualized message list for Assistant and sub-agent conversations (O(1) per row so
/// 100k-message conversations scroll and search smoothly).
view transcript(
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    said: List<chat.Message>,
    unseen: Option<chat.Message>,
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
    ui.VirtualList(follow_end: true, page_column: true, dialogue: true, unseen_from: unseen) {
        for m in said {
            let made = created(m)
            let prev_model = previous_assistant_model(said, m)
            let prev_model_label = previous_assistant_model_label(said, m)
            let same_prev = is_same_turn_prev(said, m)
            let same_next = is_same_turn_next(said, m)
            let mine = made?.owner == invoker
            let from_agent = m.turn != ""
                or if let created_by = made { created_by.who.kind() == .agent } else { false }
            let ended_turn: Option<host.Invoked> = if m.turn != "" and not same_next {
                if let t = invoked(m.turn) {
                    if t.state == "ended" or t.state == "failed" or t.state == "cancelled" {
                        .some(t)
                    } else { .none }
                } else { .none }
            } else { .none }
            ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                answer(
                    m,
                    held,
                    thread,
                    prev_model,
                    prev_model_label,
                    same_prev,
                    same_next,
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
                menu: {
                    ui.MenuItem(std.say("Reply"), icon: .reply) {
                        on choose: set(reply_scope, scope).then(set(replying, .some(m)))
                    }
                    if not m.body.is_empty() {
                        ui.MenuItem(std.say("Copy"), icon: .copy) {
                            on choose: chat.copy_text(m)
                        }
                    }
                    if let d = held {
                        ui.MenuItem(std.say("Fork from here"), icon: .git_branch) {
                            on choose: if let th = thread {
                                chat.fork_thread(d, th, up_to: .some(m))
                            } else { chat.fork_thread(d, d, up_to: .some(m)) }
                        }
                    }
                    if mine and not from_agent and not m.body.is_empty() {
                        ui.MenuItem(std.say("Edit message"), icon: .pencil) {
                            on choose: set(edit_scope, scope)
                                .then(set(revised, m.body))
                                .then(set(editing, .some(m)))
                        }
                    }
                    if let t = ended_turn {
                        ui.MenuItem(std.say("Regenerate"), icon: .refresh) {
                            on choose: host.retry(t.record)
                        }
                        if let th = thread {
                            ui.MenuItem(std.say("Continue"), icon: .arrow_right) {
                                on choose: chat.continue_answer(th, m)
                            }
                        } else if let d = held {
                            ui.MenuItem(std.say("Continue"), icon: .arrow_right) {
                                on choose: chat.continue_answer(d, m)
                            }
                        }
                    }
                    ui.MenuItem(
                        if m.pinned { std.say("Unpin") } else { std.say("Pin") },
                        icon: if m.pinned { .pin_off } else { .pin },
                    ) {
                        on choose: chat.pin(m)
                    }
                    if mine {
                        ui.MenuSeparator()
                        if let th = thread {
                            ui.MenuItem(
                                std.say("Delete message"),
                                icon: .trash_2,
                                destructive: true,
                            ) {
                                on choose: chat.delete(th, m)
                            }
                        } else if let d = held {
                            ui.MenuItem(
                                std.say("Delete message"),
                                icon: .trash_2,
                                destructive: true,
                            ) {
                                on choose: chat.delete(d, m)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One message of the conversation: optional model-switch banner, reply quote, pinned indicator,
/// live/folded reasoning, Markdown body or inline editor, attachments, calm tool trace, linked
/// workspace items, and hover quick actions (Copy, Reply, Fork, Edit, Regenerate, Continue, Pin, Delete).
view answer(
    m: chat.Message,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    prev_model: Text,
    prev_model_label: Text,
    same_prev: Bool,
    same_next: Bool,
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
        stack(gap: .tight) {
            rich_input(bind: revised, placeholder: "Edit message", speakers: [who]) {
                on submit: chat.edit(m, revised).then(set(editing, .none))
            }
            row(gap: .tight, align: .center) {
                ui.Button("Save", icon: .check, role: .primary, size: .small) {
                    on press: chat.edit(m, revised).then(set(editing, .none))
                }
                ui.Button("Cancel", role: .plain, size: .small) {
                    on press: set(editing, .none)
                }
            }
        }
    } else {
        chat.said(m)
    }
    chat.attachments(m)
    if m.turn != "" and not same_next {
        turn_trace(m, held, thread)
        let non_field = linked(m).filter(l -> l.how != .field)
        if not non_field.is_empty() {
            std.linked(m, compact: true)
        }
    }
    let mine = created(m)?.owner == invoker
    let from_agent = m.turn != ""
        or if let made = created(m) { made.who.kind() == .agent } else { false }
    let ended_turn: Option<host.Invoked> = if m.turn != "" and not same_next {
        if let t = invoked(m.turn) {
            if t.state == "ended" or t.state == "failed" or t.state == "cancelled" {
                .some(t)
            } else { .none }
        } else { .none }
    } else { .none }
    ui.HoverToolbar {
        if not m.body.is_empty() {
            button(chat.copy_text(m), icon_only: true)
        }
        ui.Button(std.say("Reply"), icon: .reply, icon_only: true) {
            on press: set(reply_scope, scope).then(set(replying, .some(m)))
        }
        if let d = held {
            ui.Button(std.say("Fork from here"), icon: .git_branch, icon_only: true) {
                on press: if let th = thread {
                    chat.fork_thread(d, th, up_to: .some(m))
                } else { chat.fork_thread(d, d, up_to: .some(m)) }
            }
        }
        if mine and not from_agent and not m.body.is_empty() {
            ui.Button("Edit message", icon: .pencil, icon_only: true) {
                on press: set(edit_scope, scope)
                    .then(set(revised, m.body))
                    .then(set(editing, .some(m)))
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
}

/// Calm, de-slopped trace of one assistant turn: nothing for plain-text replies with zero tool
/// calls; live progress and inline approvals while active; one compact collapsible activity row
/// with human summaries, Undo, and Retry/Continue once finished.
view turn_trace(m: chat.Message, held: Option<chat.Direct>, thread: Option<chat.Thread>) {
    if let t = invoked(m.turn) {
        let total = t.calls.count()
        let active = t.state == "running" or t.state == "waiting"
        let finished = t.calls.filter(c -> is_step_done(c)).count()
        let edited_count = turn_change_count(t)
        let made_items = if not t.made.is_empty() {
            t.made
        } else {
            t.calls.flat_map(
                c -> match invoked(c) {
                    .some(s) => s.made,
                    .none => [],
                },
            )
        }
        let has_changes = edited_count > 0 or not made_items.is_empty()
        let meta_line = if not active { turn_meta_caption(t) } else { "" }
        let show_trace = total > 0
            or t.failure != ""
            or t.output != ""
            or has_changes
            or t.state == "failed"
            or t.state == "cancelled"
            or meta_line != ""
        if show_trace {
            stack(gap: .tight) {
                if active and total > 0 {
                    // Live active tool progress: inline spinner, step count, progress bar, and live steps.
                    row(gap: .tight, align: .center, wrap: true) {
                        if t.state == "waiting" {
                            ui.Icon(.hand, size: .small, tone: .warning)
                            ui.Text(turn_progress_label(t, finished, total), role: .caption)
                        } else {
                            ui.Spinner(
                                label: turn_progress_label(t, finished, total),
                                beside: .caption,
                            )
                            ui.Text(turn_progress_label(t, finished, total), role: .caption)
                        }
                        ui.Text("{finished} of {total} steps", role: .caption, secondary: true)
                        if t.duration_ms > 0 {
                            ui.Text(format_duration(t.duration_ms), role: .caption, secondary: true)
                        }
                        spacer()
                        chat.turn_control(t)
                    }
                    if total > 1 {
                        let ratio = finished.to_float() / total.to_float()
                        ui.ProgressBar(
                            value: ratio,
                            accessible_name: turn_progress_label(t, finished, total),
                        )
                    }
                    for c in t.calls {
                        if let s = invoked(c) {
                            step_trace_card(c, s, t.undoable)
                        }
                    }
                } else if total > 0
                    or t.output != ""
                    or t.state == "failed"
                    or t.state == "cancelled" {
                    // Completed or failed turn: single quiet collapsible activity row.
                    ui.DisclosureRow(
                        turn_header(t, total),
                        dense: true,
                        expanded: if t.state == "failed" { .some(true) } else { .none },
                    ) {
                        trailing: {
                            row(gap: .tight, align: .center) {
                                if t.undoable and not has_changes {
                                    ui.Button("Undo", icon: .undo_2, size: .small, role: .plain) {
                                        on press: host.undo(t.record)
                                    }
                                }
                                if t.state == "failed" or t.state == "cancelled" {
                                    chat.turn_control(t)
                                    if let th = thread {
                                        button(chat.continue_answer(th, m), icon_only: true)
                                    } else if let d = held {
                                        button(chat.continue_answer(d, m), icon_only: true)
                                    }
                                }
                            }
                        }
                        stack(gap: .tight) {
                            for c in t.calls {
                                if let s = invoked(c) {
                                    step_trace_card(c, s, t.undoable)
                                }
                            }
                            if t.output != "" {
                                ui.DisclosureRow(std.say("Turn output"), dense: true) {
                                    ui.Text(t.output, role: .code)
                                }
                            }
                            if t.failure != ""
                                and not t.calls.any(c -> invoked(c)?.failure == .some(t.failure)) {
                                row(gap: .tight, align: .center) {
                                    ui.Icon(.triangle_alert, size: .small, tone: .danger)
                                    ui.Text(human_failure(t.failure), role: .caption, fill: 1.0)
                                }
                            }
                        }
                    }
                }
                if has_changes {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Icon(.pencil, size: .small, tone: .info)
                        ui.Text(
                            if edited_count == 1 {
                                "1 workspace change"
                            } else if edited_count > 1 {
                                "{edited_count} workspace changes"
                            } else { "Workspace updated" },
                            role: .caption,
                            secondary: true,
                        )
                        for res in made_items {
                            let info = meta(res)
                            ui.Chip(
                                if info.title != "" { info.title } else { std.say("Open item") },
                                icon: .arrow_up_right,
                            ) {
                                on press: session.open(res)
                            }
                        }
                        spacer()
                        if t.undoable {
                            ui.Button("Undo", icon: .undo_2, size: .small, role: .plain) {
                                on press: host.undo(t.record)
                            }
                        }
                    }
                }
                if meta_line != ""
                    and total == 0
                    and t.output == ""
                    and t.state != "failed"
                    and t.state != "cancelled" {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Text(meta_line, role: .caption, secondary: true)
                    }
                } else if active and total == 0 and t.duration_ms >= 1000 {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Text(format_duration(t.duration_ms), role: .caption, secondary: true)
                    }
                }
            }
        }
    }
}

/// One typed action call inside a turn trace: clean human summary, duration, clickable app chip,
/// shared host-offer approval controls, and collapsible technical details/output.
view step_trace_card(call_id: Text, s: host.Invoked, turn_undoable: Bool) {
    let place = chat.acted_in(s)
    stack(gap: .tight) {
        row(gap: .tight, align: .center, wrap: true) {
            if s.state == "running" {
                ui.Spinner(label: "", beside: .caption)
            } else {
                ui.Icon(
                    if s.state == "failed" {
                        .triangle_alert
                    } else if s.state == "waiting" {
                        .hand
                    } else if s.state == "cancelled" { .circle_x } else { .circle_check },
                    size: .small,
                    tone: if s.state == "failed" {
                        .danger
                    } else if s.state == "waiting" {
                        .warning
                    } else if s.state == "ended" { .success } else { .neutral },
                )
            }
            ui.Text(
                chat.step_said(s, place),
                role: .caption,
                secondary: s.state != "waiting" and s.state != "running",
                fill: 1.0,
                truncate: s.state == "ended" or s.state == "undone",
            )
            if s.duration_ms > 0 {
                ui.Text(format_duration(s.duration_ms), role: .caption, secondary: true)
            }
            if let a = place {
                if let made = s.made.first() {
                    ui.Chip(a.name, icon: a.icon) {
                        on press: session.open(made)
                    }
                } else {
                    ui.Chip(a.name, icon: a.icon) {
                        on press: session.open_app(app: a.key)
                    }
                }
            } else if let made = s.made.first() {
                let info = meta(made)
                ui.Chip(
                    if info.title != "" { info.title } else { std.say("Open item") },
                    icon: .arrow_up_right,
                ) {
                    on press: session.open(made)
                }
            }
            if s.undoable and not turn_undoable {
                ui.Button("Undo", icon: .undo_2, size: .small, role: .plain) {
                    on press: host.undo(s.record)
                }
            }
            if s.state == "failed" {
                ui.Badge("Failed", tone: .danger)
            }
        }
        if s.state == "waiting" {
            chat.step_approval(call_id, s)
        }
        if s.failure != "" {
            ui.Text(human_failure(s.failure), role: .caption)
        }
        if s.output != "" or s.action != "" or s.undoable and turn_undoable {
            ui.DisclosureRow(std.say("Details"), dense: true) {
                stack(gap: .tight) {
                    if s.action != "" {
                        ui.Text(s.action, role: .code)
                    }
                    if s.output != "" {
                        ui.Text(s.output, role: .code)
                    }
                    if s.undoable and turn_undoable {
                        ui.Button("Undo", icon: .undo_2, size: .small, role: .plain) {
                            on press: host.undo(s.record)
                        }
                    }
                }
            }
        }
    }
}

/// Calm in-stream status indicator rendered inside the conversation stream (never glued naked
/// above the prompt input): shows approval prompts while waiting, a clear inline error banner
/// with Retry and Switch model whenever a turn fails, is stopped, or times out (never staying
/// stuck on "Thinking…"), or a subtle spinner immediately after sending a prompt.
view working_hint(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    last: Option<chat.Message>,
    turn: Option<host.Invoked>,
    failed_turn: Option<host.Invoked>,
    pending_scope: State<Text>,
    pending_timed_out: State<Text>,
    scope: Text,
    place: State<Text>,
) {
    state wait_secs: Int = 0
    if let t = turn {
        if t.state == "waiting" {
            row(gap: .tight, align: .center, padding: .related) {
                ui.Icon(.hand, size: .small, tone: .warning)
                ui.Text("Waiting for your answer", role: .caption, secondary: true)
                if t.duration_ms >= 1000 {
                    ui.Text(format_duration(t.duration_ms), role: .caption, secondary: true)
                }
            }
        } else if t.state == "running"
            and t.calls.is_empty()
            and match last {
                .some(lm) => lm.body.is_empty(),
                .none => true,
            } {
            every 1s: set(wait_secs, wait_secs + 1)
            let live_ms = if t.duration_ms >= 1000 { t.duration_ms } else { wait_secs * 1000 }
            let model_name = if t.model != "" {
                friendly_model_name(t.provider, t.model)
            } else { active_model_display(ag) }
            let status_copy = if live_ms >= 12000 and model_name != "" {
                std.say("{model_name} is still working…")
            } else if model_name != "" {
                std.say("Thinking… ({model_name})")
            } else { std.say("Thinking…") }
            row(gap: .tight, align: .center, padding: .related) {
                chat.pending_status(status_copy)
                if live_ms >= 2000 {
                    ui.Text(format_duration(live_ms), role: .caption, secondary: true)
                }
                spacer()
                ui.Button("Stop", icon: .square, role: .plain, size: .small) {
                    on press: host
                        .cancel(t.record)
                        .then(set(pending_scope, ""))
                        .then(set(wait_secs, 0))
                }
            }
        }
    } else if let ft = failed_turn {
        let reason = if ft.failure != "" {
            human_failure(ft.failure)
        } else if ft.state == "cancelled" {
            std.say("This reply was stopped before finishing.")
        } else {
            std.say("The assistant couldn't finish this reply.")
        }
        stack(gap: .tight, padding: .related) {
            ui.EmptyState(reason, icon: .triangle_alert, error: true, inline: true)
            row(gap: .tight, align: .center, wrap: true) {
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
    } else if pending_scope == scope {
        if let m = last {
            if m.turn == "" and created(m)?.who == invoker.principal() {
                if ag.state == .paused {
                } else if not has_model(models.models) {
                    // The paused banner in the foot explains why no reply is coming.
                    stack(gap: .tight, padding: .related) {
                        ui.EmptyState(
                            "No AI model is connected",
                            icon: .triangle_alert,
                            message: "Connect or enable a model provider so the assistant can reply.",
                            error: true,
                            inline: true,
                        )
                        row(gap: .tight, align: .center, wrap: true) {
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
                    stack(gap: .tight, padding: .related) {
                        ui.EmptyState(
                            "No response arrived yet",
                            icon: .triangle_alert,
                            message: "The model may be unreachable or busy. You can retry or switch models.",
                            error: true,
                            inline: true,
                        )
                        row(gap: .tight, align: .center, wrap: true) {
                            ui.Button("Retry", icon: .refresh, role: .primary, size: .small) {
                                on press: if let th = thread {
                                    chat
                                        .send_with_files(
                                            chat.conversations,
                                            th,
                                            m.body,
                                        )
                                        .then(
                                            set(pending_timed_out, ""),
                                        )
                                        .then(
                                            set(pending_scope, scope),
                                        )
                                } else if let d = held {
                                    chat
                                        .send_with_files(
                                            chat.conversations,
                                            d,
                                            m.body,
                                        )
                                        .then(
                                            set(pending_timed_out, ""),
                                        )
                                        .then(
                                            set(pending_scope, scope),
                                        )
                                } else {
                                    chat
                                        .write_to(
                                            chat.conversations,
                                            who,
                                            m.body,
                                        )
                                        .then(
                                            set(pending_timed_out, ""),
                                        )
                                        .then(
                                            set(pending_scope, scope),
                                        )
                                }
                            }
                            ui.Button("Switch model", icon: .sparkles, role: .plain, size: .small) {
                                on press: set(pending_scope, "")
                                    .then(
                                        set(pending_timed_out, ""),
                                    )
                                    .then(set(place, "/models"))
                            }
                            ui.Button("Dismiss", role: .plain, size: .small) {
                                on press: set(pending_scope, "").then(set(pending_timed_out, ""))
                            }
                        }
                    }
                } else {
                    after 45s: set(pending_timed_out, scope)
                    every 1s: set(wait_secs, wait_secs + 1)
                    let model_name = active_model_display(ag)
                    let status_copy = if wait_secs >= 12 and model_name != "" {
                        std.say("{model_name} is still working…")
                    } else if model_name != "" {
                        std.say("Thinking… ({model_name})")
                    } else { std.say("Thinking…") }
                    row(gap: .tight, align: .center, padding: .related) {
                        chat.pending_status(status_copy)
                        if wait_secs >= 2 {
                            ui.Text(
                                format_duration(wait_secs * 1000),
                                role: .caption,
                                secondary: true,
                            )
                        }
                    }
                }
            }
        }
    } else if let m = last {
        if m.turn == "" and created(m)?.who == invoker.principal() {
            chat.pending_status("Thinking…")
        }
    }
}

/// Before the first message: what the assistant is for, and a few things to ask it, each sent as
/// the person's first message when pressed.
view welcome(
    a: Assistant,
    thread: Option<chat.Thread>,
    subs: List<workspace.Agent>,
    place: State<Text>,
) {
    let skills = chat.conversations.skills.filter(s -> s.name.trim() != "").take(2)
    stack(gap: .group, padding: .group, align: .center, fill) {
        spacer()
        ui.EmptyState(
            "What can I do for you?",
            icon: .sparkles,
            message: "Ask a question, draft a note, organize tasks, or delegate work to a sub-agent.",
            inline: true,
        )
        stack(gap: .tight, align: .center, max: 28rem) {
            for s in subs.filter(s -> s.sub?.stands == .some(.needs_person)).take(2) {
                if let sub = s.sub {
                    ui.Button("Review {sub.job}", icon: .hand, size: .small) {
                        on press: set(place, "/sub/{s.id}")
                    }
                }
            }
            if let summary = history.history.summary {
                for brief in summary.briefs.filter(b -> b.title.trim() != "").take(1) {
                    let prompt = std.say("Catch me up on {brief.title}")
                    suggestion(a, thread, prompt)
                }
            }
            for skill in skills.take(1) {
                suggestion(a, thread, std.say("Use the {skill.name} skill"))
            }
            for idea in ideas() {
                suggestion(a, thread, idea)
            }
        }
        spacer()
    }
}

view suggestion(a: Assistant, thread: Option<chat.Thread>, prompt: Text) {
    ui.Button(prompt, icon: .arrow_up_right, fill) {
        on press: if let t = thread {
            ask_in_thread(a, t, RichText(prompt))
        } else { ask(a, RichText(prompt)) }
    }
}

/// What the welcome offers to ask first.
fn ideas() -> List<Text> {
    [
        std.say("What's on my plate today?"),
        std.say("Write a note with my ideas for this week"),
        std.say("What changed in the workspace lately?"),
        std.say("Summarize my unread mail and messages"),
    ]
}

/// Formats a model's subtitle cleanly: context window + real capabilities, without echoing
/// a redundant lowercase copy of the label (e.g. never `gpt-6.3-astra` under `GPT-6.3-Astra`).
fn model_subtitle(m: models.OfferedModel) -> Text {
    let same_name = m.id.lower().replace("-", " ") == m.label.lower().replace("-", " ")
    let base = if not same_name { m.id } else { "" }
    let ctx = if let w = m.context_window {
        let millions = w / 1000000
        let thousands = w / 1000
        if w >= 1000000 { "{millions}M" } else if w >= 1000 { "{thousands}K" } else { "" }
    } else { "" }
    let vis = if m.vision { std.say("Vision") } else { "" }
    let reason = if not m.supported_reasoning.is_empty() { std.say("Reasoning") } else { "" }
    let parts = [base, ctx, vis, reason].filter(s -> s != "")
    parts.join(" · ")
}

/// Resolves the friendly display name of the model currently active for `ag`.
fn active_model_display(ag: workspace.Agent) -> Text {
    let p = models.models
    let offered = p.providers.filter(x -> x.enabled and x.configured)
    let pinned = (ag.model ?? "").trim()
    let prefix = pinned.split("/").first() ?? ""
    let named_provider = offered.find(x -> x.id.lower() == prefix.lower())
        ?? offered.find(x -> x.name.lower() == prefix.lower())
    let pinned_provider = if pinned.starts_with("{prefix}/") { named_provider } else { .none }
    let model = if pinned_provider != .none {
        pinned.slice(prefix.len() + 1, pinned.len()).trim()
    } else { pinned }
    let active_provider = if pinned_provider != .none {
        pinned_provider
    } else {
        let by_model = offered.find(x -> x.models.any(m -> m.id == model or m.label == model))
        if by_model != .none {
            by_model
        } else {
            offered.find(x -> p.default_provider == .some(x.id)) ?? offered.first()
        }
    }
    let active_model = if model != "" { model } else { active_provider?.default_model ?? "" }
    if let provider = active_provider {
        let entry = provider.models.find(m -> m.id == active_model or m.label == active_model)
        entry?.label ?? active_model
    } else { active_model }
}

/// The model and reasoning effort pickers shared by Assistant's composers.
view model_controls(ag: workspace.Agent, place: State<Text>) {
    state refresh_note: Text = ""
    let p = models.models
    let offered = p.providers.filter(x -> x.enabled and x.configured)
    let pinned = (ag.model ?? "").trim()
    let prefix = pinned.split("/").first() ?? ""
    let named_provider = offered.find(x -> x.id.lower() == prefix.lower())
        ?? offered.find(x -> x.name.lower() == prefix.lower())
    let pinned_provider = if pinned.starts_with("{prefix}/") { named_provider } else { .none }
    let model = if pinned_provider != .none {
        pinned.slice(prefix.len() + 1, pinned.len()).trim()
    } else { pinned }
    let active_provider = if pinned_provider != .none {
        pinned_provider
    } else {
        let by_model = offered.find(x -> x.models.any(m -> m.id == model or m.label == model))
        if by_model != .none {
            by_model
        } else {
            offered.find(x -> p.default_provider == .some(x.id)) ?? offered.first()
        }
    }
    let active_model = if model != "" { model } else { active_provider?.default_model ?? "" }
    let active_entry = if let provider = active_provider {
        provider.models.find(m -> m.id == active_model or m.label == active_model)
    } else { .none }
    let label = active_entry?.label ?? active_model
    ui.PopoverButton(
        if label != "" { label } else { std.say("Model") },
        icon: .sparkles,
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
                        if not chat_models.is_empty() {
                            ui.Text(provider.name, role: .label)
                            for m in chat_models {
                                ui.ListRow(
                                    m.label,
                                    secondary: model_subtitle(m),
                                    selected: active_provider?.id == .some(provider.id)
                                        and (active_model == m.id or active_model == m.label),
                                ) {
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
                            ui.Text(provider.name, role: .label)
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
                                            std.say("Couldn't refresh models for {provider.name}")
                                        } else { "" },
                                    )
                                }
                            }
                        }
                    }
                }
            }
            ui.Rule()
            row(gap: .tight, align: .center) {
                if let provider = active_provider {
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
                spacer()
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
            let effective_effort = chosen_effort ?? model_default ?? supported.first() ?? "medium"
            let effort_name = effort_label(.some(effective_effort))
            ui.PopoverButton(
                std.say("Effort: {effort_name}"),
                icon: .sliders_horizontal,
                side: .above,
            ) {
                stack(gap: .tight) {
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

/// Whether the message immediately before `m` belongs to the same assistant turn (O(1)).
fn is_same_turn_prev(said: List<chat.Message>, m: chat.Message) -> Bool {
    if m.turn == "" {
        return false
    }
    if let idx = said.index_of(m) {
        if idx > 0 {
            if let prev = said.at(idx - 1) {
                return prev.turn == m.turn
            }
        }
    }
    false
}

/// Whether the message immediately after `m` belongs to the same assistant turn (O(1)).
fn is_same_turn_next(said: List<chat.Message>, m: chat.Message) -> Bool {
    if m.turn == "" {
        return false
    }
    if let idx = said.index_of(m) {
        if idx + 1 < said.len() {
            if let next = said.at(idx + 1) {
                return next.turn == m.turn
            }
        }
    }
    false
}

/// The model key of the preceding assistant turn before `m`, checked in O(1) via `index_of` and
/// `at` (bounded to at most 6 preceding messages so 100k-message conversations stay O(1)).
fn previous_assistant_model(said: List<chat.Message>, m: chat.Message) -> Text {
    if m.turn == "" {
        return ""
    }
    let pos = said.index_of(m)
    if let idx = pos {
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
    }
    ""
}

/// Friendly model label of the preceding assistant turn before `m`, for handover banners.
fn previous_assistant_model_label(said: List<chat.Message>, m: chat.Message) -> Text {
    if m.turn == "" {
        return ""
    }
    let pos = said.index_of(m)
    if let idx = pos {
        for step in [1, 2, 3, 4, 5, 6] {
            if idx >= step {
                if let prev = said.at(idx - step) {
                    if prev.turn != "" and prev.turn != m.turn {
                        if let t = invoked(prev.turn) {
                            let label = friendly_model_name(t.provider, t.model)
                            if label != "" {
                                return label
                            }
                        }
                    }
                }
            }
        }
    }
    ""
}

/// Friendly model label of the most recent assistant turn in `said` (O(1) bounded tail scan).
fn last_assistant_model_label(said: List<chat.Message>) -> Text {
    let n = said.len()
    for offset in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        if n >= offset {
            if let m = said.at(n - offset) {
                if m.turn != "" {
                    if let t = invoked(m.turn) {
                        let label = friendly_model_name(t.provider, t.model)
                        if label != "" {
                            return label
                        }
                    }
                }
            }
        }
    }
    ""
}

/// Friendly model label currently selected for `ag` (pinned agent override or workspace default).
fn active_agent_model_label(ag: workspace.Agent) -> Text {
    let p = models.models
    let offered = p.providers.filter(x -> x.enabled and x.configured)
    let pinned = (ag.model ?? "").trim()
    let prefix = pinned.split("/").first() ?? ""
    let named_provider = offered.find(x -> x.id.lower() == prefix.lower())
        ?? offered.find(x -> x.name.lower() == prefix.lower())
    let pinned_provider = if pinned.starts_with("{prefix}/") { named_provider } else { .none }
    let model = if pinned_provider != .none {
        pinned.slice(prefix.len() + 1, pinned.len()).trim()
    } else { pinned }
    let active_provider = if pinned_provider != .none {
        pinned_provider
    } else {
        let by_model = offered.find(x -> x.models.any(m -> m.id == model or m.label == model))
        if by_model != .none {
            by_model
        } else {
            offered.find(x -> p.default_provider == .some(x.id)) ?? offered.first()
        }
    }
    let active_model = if model != "" { model } else { active_provider?.default_model ?? "" }
    if let provider = active_provider {
        let entry = provider.models.find(m -> m.id == active_model or m.label == active_model)
        entry?.label ?? active_model
    } else { active_model }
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

/// Recent assistant turn cost in `said` (same-module O(1) tail scan, never materializes 100k items).
fn recent_cost(said: List<chat.Message>) -> Float {
    let n = said.len()
    let total = 0.0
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
                if m.turn != "" {
                    if let t = invoked(m.turn) {
                        total = total + t.cost
                    }
                }
            }
        }
    }
    total
}

/// Recent token count across the last 32 messages in `said` (O(1) bounded tail scan, skipping
/// consecutive messages from the same turn so multi-message turns are counted once).
fn recent_tokens(said: List<chat.Message>) -> Int {
    let n = said.len()
    let total = 0
    let last_turn = ""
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
                if m.turn != "" and m.turn != last_turn {
                    last_turn = m.turn
                    if let t = invoked(m.turn) {
                        let used = if t.tokens > 0 {
                            t.tokens
                        } else { t.input_tokens + t.output_tokens }
                        total = total + used
                    }
                }
            }
        }
    }
    total
}

view model_management(a: Assistant, p: models.ModelProviders) {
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
                        let prov_secondary = if not provider.configured {
                            std.say("Not connected")
                        } else if acct != "" and def != "" {
                            "{acct} · {def}"
                        } else if def != "" { def } else { acct }
                        ui.ListRow(
                            provider.name,
                            secondary: prov_secondary,
                            icon: if provider.signs_in { .fingerprint } else { .cloud },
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
                            and (key_for == provider.id or not provider.configured and key_for == "") {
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
                setup(a, p, onboarding: false)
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

/// Setting up the model the assistant answers with, in the window itself: signing in to an account
/// the person already pays for, or keeping an API key. Everything is kept where Settings keeps it,
/// through the same actions, and Settings has every other choice.
view setup(a: Assistant, p: models.ModelProviders, onboarding: Bool = true) {
    state sign_in: Text = ""
    state sign_in_code: Text = ""
    state sign_in_page: Text = ""
    state key: Text = ""
    state note: Text = ""
    let keyless = p.providers.find(x -> onboarding and not x.signs_in and not x.configured)
    stack(gap: .group, padding: .group, align: .center, fill: 1.0) {
        if onboarding {
            spacer()
            ui.EmptyState(
                "Choose the AI your assistant uses",
                icon: .sparkles,
                message: if note != "" {
                    note
                } else {
                    "Sign in with an account you already have, or use an API key."
                },
                error: note != "",
                inline: true,
            )
        } else if note != "" {
            ui.Text(note, role: .caption)
        }
        if sign_in != "" {
            stack(gap: .group, align: .center, max: 26rem) {
                if sign_in_code != "" {
                    ui.Card {
                        stack(gap: .related, align: .center, padding: .group) {
                            ui.Text(
                                "Enter this code on the sign-in page:",
                                role: .caption,
                                secondary: true,
                            )
                            ui.Text(sign_in_code, role: .code)
                            ui.Button("Copy code", icon: .copy, size: .small) {
                                on press: copy_sign_in_code(sign_in_code)
                            }
                        }
                    }
                }
                if sign_in_page != "" {
                    ui.Link(sign_in_page, label: "Open sign-in page", role: .subheading)
                }
                ui.Text("Waiting for sign-in to complete…", role: .caption, secondary: true)
                row(gap: .related, align: .center) {
                    ui.Button("I've signed in", icon: .check, size: .small) {
                        on press: {
                            let state = models.wait_sign_in(signIn: sign_in)
                            match state {
                                .done(provider) => set(sign_in, "").then(set(note, "")),
                                .waiting => set(note, "The sign-in isn't finished yet."),
                                .failed(reason) => set(sign_in, "")
                                    .then(
                                        set(note, "The sign-in didn't finish: {reason}"),
                                    ),
                            }
                        }
                    }
                    ui.Button("Cancel", role: .plain, size: .small) {
                        on press: models.cancel_sign_in(signIn: sign_in).then(set(sign_in, ""))
                    }
                }
            }
        } else if let provider = keyless {
            stack(gap: .related, align: .center) {
                row(gap: .related, align: .center) {
                    ui.TextInput(
                        bind: key,
                        placeholder: "Your {provider.name} API key",
                        secret: true,
                    ) {
                        on submit: {
                            if key.trim() == "" {
                                set(note, "Paste your {provider.name} API key first")
                            } else {
                                models
                                    .set_key(
                                        provider: provider.id,
                                        key: key,
                                    )
                                    .then(set(key, ""))
                                    .then(set(note, ""))
                            }
                        }
                    }
                    ui.Button("Use this key", role: .primary) {
                        on press: {
                            if key.trim() == "" {
                                set(note, "Paste your {provider.name} API key first")
                            } else {
                                models
                                    .set_key(
                                        provider: provider.id,
                                        key: key,
                                    )
                                    .then(set(key, ""))
                                    .then(set(note, ""))
                            }
                        }
                    }
                }
                ui.Button("Choose another way", role: .plain, size: .small) {
                    on press: models
                        .remove_provider(provider: provider.id)
                        .then(set(key, ""))
                        .then(set(note, ""))
                }
            }
        } else {
            stack(gap: .related, align: .center, max: 22rem) {
                ui.Button(
                    "Sign in with ChatGPT",
                    icon: .openai,
                    role: if onboarding { .primary } else { .secondary },
                    fill,
                ) {
                    on press: {
                        let step = models.begin_sign_in(using: .subscription)
                        set(sign_in, step.sign_in)
                            .then(set(sign_in_code, step.code))
                            .then(set(sign_in_page, step.page))
                            .then(set(note, ""))
                    }
                }
                ui.Button("Sign in with GitHub Copilot", icon: .github_copilot, fill) {
                    on press: {
                        let step = models.begin_sign_in(service: "github-copilot")
                        set(sign_in, step.sign_in)
                            .then(set(sign_in_code, step.code))
                            .then(set(sign_in_page, step.page))
                            .then(set(note, ""))
                    }
                }
                ui.Button("Use Claude", icon: .claude, fill) {
                    on press: models.add_preset(preset: "anthropic").then(set(note, ""))
                }
                ui.Button("Use Gemini", icon: .gemini, fill) {
                    on press: models.add_preset(preset: "gemini").then(set(note, ""))
                }
                if not p.presets.is_empty() {
                    ui.MenuButton("Other provider or API key", icon: .key) {
                        for preset in p.presets {
                            ui.MenuItem(preset.name) {
                                on choose: models
                                    .add_preset(
                                        preset: preset.preset,
                                    )
                                    .then(set(note, ""))
                            }
                        }
                    }
                }
            }
        }
        if onboarding {
            spacer()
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

/// Concise automatic title derived from the first prompt of a fresh chat thread.
fn auto_thread_title(raw: Text) -> Text {
    let first_line = (raw.split("\n").first() ?? raw).trim()
    if first_line.len() > 48 { "{first_line.slice(0, 47).trim()}…" } else { first_line }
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

/// Whether a step invocation id has finished.
fn is_step_done(call_id: Text) -> Bool {
    if let s = invoked(call_id) {
        s.state == "ended" or s.state == "undone"
    } else { false }
}

/// Total workspace changes made by a turn's tool steps (or by an undoable turn itself).
fn turn_change_count(t: host.Invoked) -> Int {
    let total = if t.undoable { t.changes } else { 0 }
    for c in t.calls {
        if let s = invoked(c) {
            if s.undoable or not s.made.is_empty() or s.changes > 0 {
                total = total + s.changes
            }
        }
    }
    total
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
    let meta_text = turn_meta_caption(t)
    if meta_text != "" { "{lead} · {meta_text}" } else { lead }
}

/// Compact metadata line for a completed turn: model name, working duration, used tokens, and cost.
fn turn_meta_caption(t: host.Invoked) -> Text {
    let model_name = friendly_model_name(t.provider, t.model)
    let dur = if t.duration_ms > 0 { format_duration(t.duration_ms) } else { "" }
    let tok = format_turn_tokens(t.tokens, t.input_tokens, t.output_tokens)
    let cost = if t.cost > 0.0 { "${t.cost.round(4)}" } else { "" }
    let out = model_name
    if dur != "" {
        out = if out != "" { "{out} · {dur}" } else { dur }
    }
    if tok != "" {
        out = if out != "" { "{out} · {tok}" } else { tok }
    }
    if cost != "" {
        out = if out != "" { "{out} · {cost}" } else { cost }
    }
    out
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

/// Compact token summary for one turn (`1.8k tokens` or `1.8k tokens (1.2k in / 620 out)`).
fn format_turn_tokens(total: Int, input: Int, output: Int) -> Text {
    let used = if total > 0 { total } else { input + output }
    if used <= 0 {
        ""
    } else if input > 0 and output > 0 {
        "{format_token_count(used)} tokens ({format_token_count(input)} in / {format_token_count(output)} out)"
    } else { "{format_token_count(used)} tokens" }
}

/// Progress bar label for a turn's plan card.
fn turn_progress_label(t: host.Invoked, finished: Int, total: Int) -> Text {
    if t.state == "running" {
        if finished >= total {
            std.say("Finishing up…")
        } else {
            std.say("Running step {finished + 1} of {total}")
        }
    } else if t.state == "waiting" {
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

/// Human-readable duration from milliseconds.
fn format_duration(ms: Int) -> Text {
    if ms < 1000 {
        "{ms} ms"
    } else if ms < 60000 {
        let secs = ms / 1000
        let tenths = (ms - secs * 1000) / 100
        if tenths == 0 { "{secs}s" } else { "{secs}.{tenths}s" }
    } else {
        let total_secs = ms / 1000
        let mins = total_secs / 60
        let rem_secs = total_secs - mins * 60
        if rem_secs == 0 { "{mins}m" } else { "{mins}m {rem_secs}s" }
    }
}

/// Legible failure copy for typed failure codes, never raw identifiers.
fn human_failure(code: Text) -> Text {
    if code == "confirmation_required" {
        std.say("This action needed your confirmation before running.")
    } else if code == "denied" or code == "permission_denied" {
        std.say("The workspace's permissions did not allow this action.")
    } else if code == "cancelled" {
        std.say("This step was stopped before it finished.")
    } else if code == "timeout" {
        std.say("This step timed out before answering.")
    } else if code == "rate_limited" {
        std.say(
            "The model provider rate-limited this request. Try again in a moment or switch models.",
        )
    } else if code == "auth_failed" or code == "unauthorized" {
        std.say("The provider rejected your credentials. Check your API key or sign in again.")
    } else if code == "model_unavailable" {
        std.say("The selected model is currently unavailable. Try switching to another model.")
    } else if code == "network_error" {
        std.say("Could not reach the model provider. Check your connection and retry.")
    } else if code == "budget_exceeded" {
        std.say("The assistant reached its daily spend limit.")
    } else { code }
}
