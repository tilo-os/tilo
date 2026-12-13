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
action ask(a: Assistant, body: RichText) (icon: .send, label: "Ask the assistant") {
    require not body.is_empty() "Type a message first"
    require chat.assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require chat.assistant_member(workspace.agents) != .none "Your assistant is unavailable"
    if let member = chat.assistant_member(workspace.agents) {
        chat.write_to(chat.conversations, member, body)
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

action ask_in_thread(a: Assistant, thread: chat.Thread, body: RichText) (
    icon: .send,
    label: "Ask in chat",
) {
    require not body.is_empty() "Type a message first"
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    chat.send(thread, body)
}

action archive_chat(a: Assistant, thread: chat.Thread) (icon: .archive, label: "Archive chat") {
    require main_assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    require main_assistant_member() != .none "Your assistant is unavailable"
    require is_own_assistant_thread(invoker.principal(), thread) "That chat doesn't belong to your assistant conversation"
    chat.archive_thread(thread, archived: true)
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
    require chat.assistant(workspace.agents) != .none "Your assistant isn't set up yet"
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
view assigned_work(ag: workspace.Agent, who: Actor) {
    on show(t: tasks.Task): open(t, view: tasks.task_page)
    std.readable(of: tasks.tasks, message: "Assigned tasks could not be read") {
        let assigned = tasks.tasks.items.filter(
            t -> t.assignee == .some(who) and not tasks.closed(t.status),
        )
        ui.Docked {
            foot: {
                stack {
                    if ag.state == .paused {
                        ui.Text("{ag.name} is paused", role: .caption)
                    } else {
                        std.add_entry(
                            "Give {ag.name} a task",
                            tasks.new_task(tasks.tasks, assignee: .some(who)),
                        )
                    }
                }
            }
            if assigned.is_empty() {
                ui.EmptyState("No open tasks", icon: .list_checks)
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
    state place: Text = "/work"
    state selected_skill: Option<chat.Skill> = .none
    state main_draft: RichText = RichText("")
    state thread_draft: RichText = RichText("")
    state draft_thread: Text = ""
    on show work "Assigned work": set(place, "/work")
    on show main_chat "Main chat": set(place, "/chat")
    on show sub_agents "Sub-agents": set(place, "/sub-agents")
    on show start_sub_agent "Start a sub-agent": set(place, "/start-sub-agent")
    on show skills "Skills": set(place, "/skills")
    on show supervision "Supervision": set(place, "/supervision")
    on show models_and_keys "Models & keys": set(place, "/models")
    on show(s: chat.Skill): set(selected_skill, s).then(set(place, "/skills"))
    let subs = chat.subs_of(workspace.agents, ag)
    let active_subs = subs.filter(s -> is_sub_active(s)).count()
    let skill_count = chat.conversations.skills.count()
    let direct = conversation_with(invoker.principal(), who)
    let threads: List<chat.Thread> = if let d = direct {
        d.threads.filter(t -> not t.archived)
    } else { [] }
    let thread = threads.find(t -> place == "/thread/{t.id()}")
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
        } else if let t = thread { t.name } else { std.say("Assistant") },
        sidebar_title: std.say("Assistant"),
    ) {
        actions: {
            if place == "/chat" {
                ui.Button("Open the model settings", icon: .settings, icon_only: true) {
                    on press: open_model_settings(a)
                }
            }
            ui.SearchButton()
        }
        sidebar: {
            ui.NavList(
                selected: if place.starts_with("/thread/") and thread == .none {
                    "/chat"
                } else { place },
            ) {
                ui.NavItem("/work", std.say("Assigned work"), icon: .list_checks) {
                    on select: set(place, "/work")
                }
                ui.NavSection(std.say("Chats"), collapsible: true) {
                    ui.NavItem(
                        "/chat",
                        std.say("Ask a question"),
                        icon: .sparkles,
                        secondary: if ag.state == .paused { std.say("Paused") } else { "" },
                    ) {
                        on select: set(place, "/chat")
                    }
                    for t in threads {
                        let path = "/thread/{t.id()}"
                        ui.NavItem(path, t.name, icon: .message_circle, item: t) {
                            on select: if draft_thread == path {
                                set(place, path)
                            } else {
                                set(thread_draft, RichText(""))
                                    .then(
                                        set(draft_thread, path),
                                    )
                                    .then(set(place, path))
                            }
                            menu: {
                                ui.MenuItem("Archive chat", icon: .archive) {
                                    on choose: archive_chat(a, t)
                                        .then(
                                            set(place, if place == path { "/chat" } else { place }),
                                        )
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
                                .then(set(place, path))
                        }
                    }
                }
                ui.NavSection(std.say("Sub-agents"), collapsible: true) {
                    ui.NavItem(
                        "/sub-agents",
                        std.say("All sub-agents"),
                        icon: .users,
                        secondary: if active_subs > 0 {
                            std.say("{active_subs} active")
                        } else if not subs.is_empty() { "{subs.count()}" } else { "" },
                    ) {
                        on select: set(place, "/sub-agents")
                    }
                    for s in subs {
                        if let sub = s.sub {
                            let key = "/sub/{s.id}"
                            ui.NavItem(
                                key,
                                sub.job,
                                icon: if sub.stands == .needs_person {
                                    .hand
                                } else if sub.stands == .failed {
                                    .triangle_alert
                                } else if sub.stands == .done { .circle_check } else { .users },
                                secondary: chat.standing(sub),
                            ) {
                                on select: set(place, key)
                            }
                        }
                    }
                    ui.NavItem("/start-sub-agent", std.say("Start a sub-agent"), icon: .plus) {
                        on select: set(place, "/start-sub-agent")
                    }
                }
                ui.NavSection(std.say("Manage"), collapsible: true) {
                    ui.NavItem("/models", std.say("Models & keys"), icon: .key) {
                        on select: set(place, "/models")
                    }
                    ui.NavItem(
                        "/skills",
                        std.say("Skills"),
                        icon: .book_open,
                        secondary: if skill_count > 0 { "{skill_count}" } else { "" },
                    ) {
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
                assigned_work(ag, who)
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
                    .some(sub_ag) => sub_agent_pane(a, sub_ag, place),
                    .none => conversation(a, ag, who, direct, .none, subs, place, main_draft),
                }
            } else if let t = thread {
                conversation(a, ag, who, direct, .some(t), subs, place, thread_draft)
            } else {
                conversation(a, ag, who, direct, .none, subs, place, main_draft)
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

/// One sub-agent summary card with live status, role, current step, produced outputs, inspect, and
/// stop controls.
view sub_agent_card(a: Assistant, s: workspace.Agent, sub: workspace.Sub, place: State<Text>) {
    let active = sub.stands == .working or sub.stands == .needs_person
    ui.Card(item: s, title: sub.job) {
        stack(gap: .tight) {
            row(gap: .tight, align: .center, wrap: true) {
                ui.Badge(
                    sub_status_label(sub),
                    tone: if sub.stands == .working {
                        .info
                    } else if sub.stands == .needs_person {
                        .warning
                    } else if sub.stands == .failed {
                        .danger
                    } else if sub.stands == .done { .success } else { .neutral },
                )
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
            if not sub.produced.is_empty() {
                row(gap: .tight, wrap: true, align: .center) {
                    for item in sub.produced {
                        if let url = item.url {
                            ui.Link(url, label: item.label)
                        } else {
                            ui.Badge(item.label, tone: .neutral)
                        }
                    }
                }
            }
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
            if trouble != "" {
                ui.EmptyState(trouble, icon: .triangle_alert, error: true, inline: true)
            }
            ui.TextInput(bind: job, lines: 3, placeholder: "Describe the task", autofocus: true) {
                on submit: {
                    if job.trim() == "" {
                        set(trouble, "Say what the job is first")
                    } else {
                        start_sub_agent(a, job: job)
                            .then(set(trouble, ""))
                            .then(set(job, ""))
                            .then(set(place, "/chat"))
                    }
                }
            }
            row(gap: .related, align: .center) {
                ui.Button("Start", icon: .plus, role: .primary) {
                    on press: {
                        if job.trim() == "" {
                            set(trouble, "Say what the job is first")
                        } else {
                            start_sub_agent(a, job: job)
                                .then(set(trouble, ""))
                                .then(set(job, ""))
                                .then(set(place, "/chat"))
                        }
                    }
                }
                ui.Button("Cancel", role: .plain) {
                    on press: set(trouble, "").then(set(place, "/chat"))
                }
            }
        }
    }
}

/// One sub-agent's own view: its job, role, live status, current step, stop control, and direct
/// conversation with full action traces.
view sub_agent_pane(a: Assistant, s: workspace.Agent, place: State<Text>) {
    state typed: RichText = RichText("")
    let member = chat.agent_member(s)
    let held = if let who = member {
        conversation_with(invoker.principal(), who)
    } else { .none }
    let said: List<chat.Message> = if let d = held { d.messages } else { [] }
    let turn = active_turn(said)
    let cost = recent_cost(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
    ui.Docked {
        foot: {
            if let who = member {
                stack(gap: .tight) {
                    working(said.last(), turn, who)
                    std.composer(
                        typed,
                        "Message {s.name}",
                        if let d = held {
                            chat.send(d, typed)
                        } else {
                            chat.write_to(chat.conversations, who, typed)
                        },
                        speakers: [who],
                        stop: stop,
                    )
                    row(gap: .tight, align: .center, wrap: true) {
                        model_controls(s, place)
                        spacer()
                        if cost > 0.0 {
                            ui.Text("${cost.round(4)}", role: .caption, secondary: true)
                        }
                    }
                }
            }
        }
        stack(gap: .related, fill) {
            if let sub = s.sub {
                let active = sub.stands == .working or sub.stands == .needs_person
                stack(gap: .tight, padding: .group) {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Button("All sub-agents", icon: .arrow_left, role: .plain, size: .small) {
                            on press: set(place, "/sub-agents")
                        }
                        spacer()
                        ui.Badge(
                            sub_status_label(sub),
                            tone: if sub.stands == .working {
                                .info
                            } else if sub.stands == .needs_person {
                                .warning
                            } else if sub.stands == .failed {
                                .danger
                            } else if sub.stands == .done { .success } else { .neutral },
                        )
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
                    if not sub.produced.is_empty() {
                        row(gap: .tight, wrap: true, align: .center) {
                            for item in sub.produced {
                                if let url = item.url {
                                    ui.Link(url, label: item.label)
                                } else {
                                    ui.Badge(item.label, tone: .neutral)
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
            } else if let d = held {
                ui.VirtualList(follow_end: true, page_column: true, unseen_from: first_unseen(d)) {
                    for m in said {
                        let made = created(m)
                        let prev_model = previous_assistant_model(said, m)
                        let same_prev = is_same_turn_prev(said, m)
                        let same_next = is_same_turn_next(said, m)
                        ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                            answer(m, prev_model, same_prev, same_next)
                        }
                    }
                }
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
                    row(gap: .related, align: .center, wrap: true) {
                        stack(gap: .tight, fill: 1.0) {
                            ui.Text("Model", role: .label)
                            ui.Text(
                                match ag.model {
                                    .none => "Chosen in Settings",
                                    .some(model) => model,
                                },
                            )
                        }
                        ui.Button(
                            "Change in Settings",
                            icon: .settings,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: open_model_settings(a)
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
                        ui.Badge("Acts for {ag.acts_for}", tone: .neutral)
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
                        )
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
                        if let instr = ag.instruction {
                            if instr.trim() != "" {
                                ui.Text(instr, role: .body, secondary: true)
                            } else {
                                ui.Text(
                                    "Using default assistant instructions.",
                                    role: .caption,
                                    secondary: true,
                                )
                            }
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

/// The conversation with the assistant `who`: messages with avatars, timestamps, model handoffs,
/// streaming reasoning and de-slopped action traces, plus a modern prompt field with model and
/// reasoning effort pickers at the foot.
view conversation(
    a: Assistant,
    ag: workspace.Agent,
    who: Actor,
    held: Option<chat.Direct>,
    thread: Option<chat.Thread>,
    subs: List<workspace.Agent>,
    place: State<Text>,
    typed: State<RichText>,
) {
    let said: List<chat.Message> = if let t = thread {
        t.messages
    } else if let d = held { d.messages } else { [] }
    let unseen = if let t = thread {
        first_unseen(t)
    } else if let d = held { first_unseen(d) } else { .none }
    let turn = active_turn(said)
    let cost = recent_cost(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
    ui.Docked {
        foot: {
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
                working(said.last(), turn, who)
                std.composer(
                    typed,
                    "Ask your assistant",
                    if let t = thread {
                        ask_in_thread(a, t, typed)
                    } else if let d = held {
                        chat.send(d, typed)
                    } else {
                        chat.write_to(chat.conversations, who, typed)
                    },
                    speakers: [who],
                    stop: stop,
                )
                row(gap: .tight, align: .center, wrap: true) {
                    model_controls(ag, place)
                    spacer()
                    if cost > 0.0 {
                        ui.Text("${cost.round(4)}", role: .caption, secondary: true)
                    }
                }
            }
        }
        if said.is_empty() {
            welcome(a, thread, subs, place)
        } else {
            ui.VirtualList(follow_end: true, page_column: true, unseen_from: unseen) {
                for m in said {
                    let made = created(m)
                    let prev_model = previous_assistant_model(said, m)
                    let same_prev = is_same_turn_prev(said, m)
                    let same_next = is_same_turn_next(said, m)
                    ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                        answer(m, prev_model, same_prev, same_next)
                    }
                }
            }
        }
    }
}

/// One message of the conversation: optional model handoff divider when the model changed from the
/// previous assistant turn, live/folded reasoning, formatted Markdown body or live embedded view,
/// calm action trace (only when tools ran or a turn failed), and linked workspace items.
view answer(m: chat.Message, prev_model: Text, same_prev: Bool, same_next: Bool) {
    if m.turn != "" and not same_prev {
        if let t = invoked(m.turn) {
            let cur_key = turn_model_key(t)
            if cur_key != "" and prev_model != "" and cur_key != prev_model {
                let cur_label = friendly_model_name(t.provider, t.model)
                row(gap: .tight, align: .center) {
                    ui.Icon(.sparkles, size: .small, tone: .info)
                    ui.Text(std.say("Switched to {cur_label}"), role: .caption, secondary: true)
                }
            }
        }
    }
    chat.reasoning(m)
    chat.said(m)
    if m.turn != "" and not same_next {
        turn_trace(m)
        let non_field = linked(m).filter(l -> l.how != .field)
        if not non_field.is_empty() {
            std.linked(m, compact: true)
        }
    }
}

/// Calm, de-slopped trace of one assistant turn: nothing for plain-text replies with zero tool
/// calls; live progress and inline approvals while active; one compact collapsible activity row
/// with human summaries and Undo once finished.
view turn_trace(m: chat.Message) {
    if let t = invoked(m.turn) {
        let total = t.calls.count()
        let active = t.state == "running" or t.state == "waiting"
        let finished = t.calls.filter(c -> is_step_done(c)).count()
        let edited_count = turn_change_count(t)
        let has_changes = edited_count > 0 or not t.made.is_empty()
        let show_trace = total > 0
            or t.failure != ""
            or t.output != ""
            or has_changes
            or t.state == "failed"
            or t.state == "cancelled"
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
                        }
                        ui.Text("{finished} of {total} steps", role: .caption, secondary: true)
                        if t.duration_ms > 0 {
                            ui.Text(format_duration(t.duration_ms), role: .caption, secondary: true)
                        }
                        spacer()
                        button(host.cancel(t.record), icon_only: true)
                    }
                    if total > 1 {
                        let ratio = finished.to_float() / total.to_float()
                        ui.ProgressBar(value: ratio, label: turn_progress_label(t, finished, total))
                    }
                    for c in t.calls {
                        if let s = invoked(c) {
                            step_trace_card(c, s)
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
                                    button(host.retry(t.record), icon_only: true)
                                }
                            }
                        }
                        stack(gap: .tight) {
                            for c in t.calls {
                                if let s = invoked(c) {
                                    step_trace_card(c, s)
                                }
                            }
                            if t.output != "" {
                                ui.DisclosureRow(std.say("Turn output"), dense: true) {
                                    ui.Text(t.output, role: .code)
                                }
                            }
                            if t.failure != "" {
                                ui.EmptyState(
                                    human_failure(t.failure),
                                    icon: .triangle_alert,
                                    error: true,
                                    inline: true,
                                )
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
                        for res in t.made {
                            ui.Chip("Open", icon: .arrow_up_right) {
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
            }
        }
    }
}

/// One typed action call inside a turn trace: clean human summary, duration, clickable app chip,
/// shared host-offer approval controls, and collapsible technical details/output.
view step_trace_card(call_id: Text, s: host.Invoked) {
    let place = acted_in(s)
    stack(gap: .tight) {
        row(gap: .tight, align: .center, wrap: true) {
            if s.state == "running" {
                ui.Spinner(label: step_said(s, place), beside: .caption)
                spacer()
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
                ui.Text(
                    step_said(s, place),
                    role: .caption,
                    secondary: s.state != "waiting",
                    fill: 1.0,
                    truncate,
                )
            }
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
                ui.Chip("Open", icon: .arrow_up_right) {
                    on press: session.open(made)
                }
            }
            if s.undoable {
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
        if s.output != "" or s.action != "" {
            ui.DisclosureRow(std.say("Details"), dense: true) {
                stack(gap: .tight) {
                    if s.action != "" {
                        ui.Text(s.action, role: .code)
                    }
                    if s.output != "" {
                        ui.Text(s.output, role: .code)
                    }
                }
            }
        }
    }
}

/// Whether the assistant is working, in a line over the composer: while its turn runs, and from the
/// person's message until its answer starts. Nothing while it waits for nobody.
view working(last: Option<chat.Message>, turn: Option<host.Invoked>, who: Actor) {
    if let t = turn {
        if t.state == "waiting" {
            ui.Text("Waiting for your answer", role: .caption, secondary: true)
        } else {
            ui.Spinner(label: "Working…", beside: .caption)
        }
    } else if let m = last {
        if m.turn == "" and created(m)?.who == invoker.principal() {
            ui.Spinner(label: "Thinking…", beside: .caption)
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
                    ui.Button("Review {sub.job}", icon: .hand, size: .small, fill) {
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
    ui.Button(prompt, icon: .sparkles, size: .small, fill) {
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

/// The model and reasoning effort pickers shared by Assistant's composers.
view model_controls(ag: workspace.Agent, place: State<Text>) {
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
    let label = if let provider = active_provider {
        let entry = provider.models.find(m -> m.id == active_model or m.label == active_model)
        entry?.label ?? active_model
    } else { active_model }
    ui.PopoverButton(
        if label != "" { label } else { std.say("Model") },
        icon: .sparkles,
        side: .above,
        trailing: true,
    ) {
        stack(gap: .tight) {
            ui.Scroll(max: 22rem) {
                stack(gap: .related) {
                    for provider in offered {
                        ui.Text(provider.name, role: .label)
                        for m in provider.models {
                            ui.ListRow(
                                m.label,
                                secondary: if m.id != m.label { m.id } else { "" },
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
                                } else {
                                    models.set_default(provider: provider.id, model: m.id)
                                }
                            }
                        }
                    }
                }
            }
            ui.Rule()
            ui.Button("Models & API keys", icon: .key, role: .plain, size: .small) {
                on press: set(place, "/models")
            }
        }
    }
    if let provider = active_provider {
        let current = effort_label(provider.reasoning)
        ui.PopoverButton(
            std.say("Effort: {current}"),
            icon: .sliders_horizontal,
            side: .above,
            trailing: true,
        ) {
            stack(gap: .tight) {
                let efforts: List<Option<Text>> = [
                    .none,
                    .some("none"),
                    .some("minimal"),
                    .some("low"),
                    .some("medium"),
                    .some("high"),
                    .some("xhigh"),
                ]
                for effort in efforts {
                    ui.ListRow(
                        effort_label(effort),
                        secondary: effort_description(effort),
                        selected: provider.reasoning == effort,
                    ) {
                        on activate: models.set_reasoning(provider: provider.id, effort: effort)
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
                        ui.ListRow(
                            provider.name,
                            secondary: if provider.configured {
                                provider.account ?? ""
                            } else { std.say("Not connected") },
                            icon: if provider.signs_in { .fingerprint } else { .cloud },
                        ) {
                            trailing: {
                                row(gap: .tight, align: .center) {
                                    ui.Toggle(
                                        shown: provider.enabled,
                                        label: "Enable {provider.name}",
                                    ) {
                                        on check(enabled): models.set_enabled(
                                            provider: provider.id,
                                            enabled: enabled,
                                        )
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
        ui.TextInput(bind: key, placeholder: "Your {provider.name} API key", secret: true, fill)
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
                ui.Button("Sign in with ChatGPT", icon: .openai, role: .primary, fill) {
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

/// Short badge label for a sub-agent's standing.
fn sub_status_label(sub: workspace.Sub) -> Text {
    if sub.stands == .working {
        std.say("Working")
    } else if sub.stands == .needs_person {
        std.say("Needs you")
    } else if sub.stands == .failed {
        std.say("Failed")
    } else if sub.stands == .stopped { std.say("Stopped") } else { std.say("Done") }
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
    let dur = if t.duration_ms > 0 { " · {format_duration(t.duration_ms)}" } else { "" }
    let model_name = friendly_model_name(t.provider, t.model)
    let model = if model_name != "" { " · {model_name}" } else { "" }
    let cost = if t.cost > 0.0 { " · ${t.cost.round(4)}" } else { "" }
    "{lead}{dur}{model}{cost}"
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
    } else {
        let secs = ms / 1000
        let tenths = (ms - secs * 1000) / 100
        if tenths == 0 { "{secs}s" } else { "{secs}.{tenths}s" }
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
    } else { code }
}

/// What a step did, in a line: what it was called, else what its change did, else the app it
/// acted in.
fn step_said(s: host.Invoked, place: Option<device.App>) -> Text {
    if s.title != "" {
        s.title
    } else if s.summary != "" {
        s.summary
    } else if let a = place { "Used {a.name}" } else { "A step" }
}

/// The installed app a step acted in, as its call names it (`<app>#<action>`): none for a step
/// of no app this device has.
fn acted_in(s: host.Invoked) -> Option<device.App> {
    let named = s.action.split("#").first() ?? ""
    let key = if named.starts_with("tl.") { named.slice(3, named.len()) } else { named }
    if key == "" {
        .none
    } else {
        device.apps.installed.find(a -> a.key == key)
    }
}
