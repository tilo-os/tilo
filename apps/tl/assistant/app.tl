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
use so.tilo.session as session

/// The window onto the workspace's assistant. It keeps nothing of its own: the assistant is the
/// workspace's record of its agents, and the conversation with it is the direct conversation
/// Chat keeps, so it reads the same here, in Chat and on every device.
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
    require chat.assistant_member(workspace.agents) != .none "Your assistant isn't set up yet"
    if let member = chat.assistant_member(workspace.agents) {
        chat.write_to(chat.conversations, member, body)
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
    require chat.assistant(workspace.agents) != .none "Your assistant isn't set up yet"
    if let ag = chat.assistant(workspace.agents) {
        let _ = chat.ask_for_sub_agent(chat.conversations, agent: ag, job: job)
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

/// Whether the workspace has a model its agents can answer with: a provider it offers them that
/// has its key or its sign-in.
fn has_model(p: models.ModelProviders) -> Bool {
    p.providers.any(x -> x.enabled and x.configured)
}

/// The direct conversation of the person looking with the assistant `who`, none before the first
/// message.
fn conversation_with(me: Actor, who: Actor) -> Option<chat.Direct> {
    chat.direct_of(chat.conversations, chat.people_of(me, who))
}

/// The window: setting up a model while the workspace has none, making the assistant while it has
/// none, and the full Assistant workspace (main chat, sub-agents, skills, and supervision) once
/// it has.
view window(a: Assistant) {
    let p = models.models
    if not has_model(p) {
        ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
            content: {
                setup(a, p)
            }
        }
    } else {
        std.readable(of: workspace.agents, message: "The workspace's agents could not be read") {
            match chat.assistant(workspace.agents) {
                .none => ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
                    content: {
                        making(a)
                    }
                },
                .some(ag) => match chat.assistant_member(workspace.agents) {
                    .none => ui.NavShell(
                        content_kind: .page,
                        title: std.say("Assistant"),
                    ) {
                        content: {
                            making(a)
                        }
                    },
                    .some(who) => workspace_view(a, ag, who),
                },
            }
        }
    }
}

/// The ready Assistant workspace: sidebar for the main conversation, sub-agents, skills and
/// supervision, with the active pane beside it.
view workspace_view(a: Assistant, ag: workspace.Agent, who: Actor) {
    state place: Text = "/chat"
    state selected_skill: Option<chat.Skill> = .none
    on show main_chat "Main chat": set(place, "/chat")
    on show start_sub_agent "Start a sub-agent": set(place, "/start-sub-agent")
    on show skills "Skills": set(place, "/skills")
    on show supervision "Supervision": set(place, "/supervision")
    on show(s: chat.Skill): set(selected_skill, s).then(set(place, "/skills"))
    let subs = chat.subs_of(workspace.agents, ag)
    ui.NavShell(
        content_kind: .document,
        title: if place == "/start-sub-agent" {
            std.say("Start a sub-agent")
        } else if place == "/skills" {
            std.say("Skills")
        } else if place == "/supervision" {
            std.say("Supervision")
        } else { std.say("Assistant") },
        sidebar_title: std.say("Assistant"),
    ) {
        sidebar: {
            ui.NavList(selected: place) {
                ui.NavItem("/chat", std.say("Assistant"), icon: .sparkles) {
                    on select: set(place, "/chat")
                }
                ui.NavSection(std.say("Sub-agents"), collapsible: true) {
                    for s in subs {
                        if let sub = s.sub {
                            let key = "/sub/{s.id}"
                            ui.NavItem(key, sub.job, icon: .users, secondary: chat.standing(sub)) {
                                on select: set(place, key)
                            }
                        }
                    }
                    ui.NavItem("/start-sub-agent", std.say("Start a sub-agent"), icon: .plus) {
                        on select: set(place, "/start-sub-agent")
                    }
                }
                ui.NavSection(std.say("Manage"), collapsible: true) {
                    ui.NavItem("/skills", std.say("Skills"), icon: .book_open) {
                        on select: set(place, "/skills").then(set(selected_skill, .none))
                    }
                    ui.NavItem("/supervision", std.say("Supervision"), icon: .shield) {
                        on select: set(place, "/supervision")
                    }
                }
            }
        }
        content: {
            if place == "/start-sub-agent" {
                start_sub_agent_pane(a, ag, place)
            } else if place == "/skills" {
                if let sk = selected_skill {
                    stack(gap: .related, fill) {
                        row(gap: .tight, align: .center) {
                            ui.Button("All skills", icon: .arrow_left, role: .plain, size: .small) {
                                on press: set(selected_skill, .none)
                            }
                        }
                        chat.skill(sk)
                    }
                } else {
                    chat.skills(chat.conversations)
                }
            } else if place == "/supervision" {
                supervision_pane(a, ag, subs)
            } else if place.starts_with("/sub/") {
                let sub_id = place.replace("/sub/", "")
                match subs.find(s -> s.id == sub_id) {
                    .some(sub_ag) => sub_agent_pane(a, sub_ag),
                    .none => conversation(a, who),
                }
            } else {
                conversation(a, who)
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
            ui.Text("Start a sub-agent", role: .title)
            ui.Text(
                "{ag.name} starts it in your conversation and reports there, so you follow it where it works.",
                role: .caption,
                secondary: true,
            )
            if trouble != "" {
                ui.EmptyState(trouble, icon: .triangle_alert, error: true, inline: true)
            }
            ui.TextInput(
                bind: job,
                lines: 3,
                placeholder: "What the sub-agent should do",
                autofocus: true,
            ) {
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

/// One sub-agent's own view: its job, role, standing, and direct conversation.
view sub_agent_pane(a: Assistant, s: workspace.Agent) {
    state typed: RichText = RichText("")
    let member = chat.agent_member(s)
    let held = if let who = member {
        conversation_with(invoker.principal(), who)
    } else { .none }
    let said: List<chat.Message> = if let d = held { d.messages } else { [] }
    let turn = chat.working_turn(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
    ui.Docked {
        foot: {
            if let who = member {
                stack(gap: .tight) {
                    row(gap: .related, align: .center) {
                        working(said, turn, who)
                        spacer()
                        chat.model_switcher(said)
                    }
                    std.composer(
                        typed,
                        "Message {s.name}",
                        ask_sub_agent(a, agent_id: s.id, body: typed),
                        speakers: [who],
                        stop: stop,
                    )
                }
            }
        }
        stack(gap: .related, fill) {
            if let sub = s.sub {
                stack(gap: .tight, padding: .group) {
                    row(gap: .related, align: .center) {
                        ui.Text(sub.job, role: .heading)
                        spacer()
                        ui.Text(chat.standing(sub), role: .caption, secondary: true)
                    }
                    if sub.role.trim() != "" {
                        ui.Text(sub.role, role: .caption, secondary: true)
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
                        ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                            answer(m, said)
                        }
                    }
                }
            }
        }
    }
}

/// Supervision: what the assistant runs on, what it spent today, its instructions and sub-agents.
view supervision_pane(a: Assistant, ag: workspace.Agent, subs: List<workspace.Agent>) {
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, fill) {
            ui.Text("Supervision", role: .title)
            ui.ListRow(title: "{ag.name} is on", icon: .bot)
            stack(gap: .tight) {
                ui.Text("Model", role: .label)
                row(gap: .related, align: .center) {
                    ui.Text(
                        match ag.model {
                            .none => "Chosen in Settings",
                            .some(model) => model,
                        },
                    )
                    ui.Button("Change in Settings", icon: .settings, role: .plain, size: .small) {
                        on press: open_model_settings(a)
                    }
                }
            }
            stack(gap: .tight) {
                ui.Text("Spent today", role: .label)
                ui.Text(chat.spend_words(ag))
            }
            if let instr = ag.instruction {
                if instr.trim() != "" {
                    stack(gap: .tight) {
                        ui.Text("Instructions", role: .label)
                        ui.Text(instr, role: .body, secondary: true)
                    }
                }
            }
            stack(gap: .tight) {
                ui.Text("Sub-agents", role: .label)
                ui.Text(
                    if subs.is_empty() {
                        "No sub-agents running"
                    } else { "{subs.len()} sub-agents" },
                    secondary: true,
                )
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

/// The conversation with the assistant `who`: what was said, each answer with what it did, and the
/// composer at the foot, with the model it answers with and whether it is working.
view conversation(a: Assistant, who: Actor) {
    state typed: RichText = RichText("")
    let held = conversation_with(invoker.principal(), who)
    let said: List<chat.Message> = if let d = held { d.messages } else { [] }
    let turn = chat.working_turn(said)
    let stop: Option<Action> = if let t = turn { .some(host.cancel(t.record)) } else { .none }
    ui.Docked {
        foot: {
            stack(gap: .tight) {
                row(gap: .related, align: .center) {
                    working(said, turn, who)
                    spacer()
                    chat.model_switcher(said)
                }
                std.composer(
                    typed,
                    "Ask your assistant",
                    ask(a, typed),
                    speakers: [who],
                    stop: stop,
                )
            }
        }
        if said.is_empty() {
            welcome(a, who)
        } else if let d = held {
            ui.VirtualList(follow_end: true, page_column: true, unseen_from: first_unseen(d)) {
                for m in said {
                    let made = created(m)
                    ui.ListItem(item: m, author: chat.writer_of(m), time: made?.at) {
                        answer(m, said)
                    }
                }
            }
        }
    }
}

/// One message of the conversation: what it says, and for one of the assistant's answers the steps
/// it took, each with what it touched, and what it asks the person before it goes on. What links to
/// it that the conversation shows already, as the answer to a question does, is not shown again
/// under it.
view answer(m: chat.Message, said: List<chat.Message>) {
    chat.reasoning(m)
    chat.said(m)
    if m.turn != "" {
        chat.turn_steps(m)
    }
    let listed = linked(m).filter(l -> said.any(x -> l.of == x)).map(l -> l.of)
    std.linked(m, compact: true, without: listed)
}

/// Whether the assistant is working, in a line over the composer: while its turn runs, and from the
/// person's message until its answer starts. Nothing while it waits for nobody.
view working(said: List<chat.Message>, turn: Option<host.Invoked>, who: Actor) {
    if let t = turn {
        if t.state == "waiting" {
            ui.Text("Waiting for your answer", role: .caption, secondary: true)
        } else {
            ui.Spinner(label: "Working…", beside: .caption)
        }
    } else if let last = said.last() {
        if last.turn == "" and created(last)?.who == invoker.principal() {
            ui.Spinner(label: "Thinking…", beside: .caption)
        }
    }
}

/// Before the first message: what the assistant is for, and a few things to ask it, each sent as
/// the person's first message when pressed.
view welcome(a: Assistant, who: Actor) {
    stack(gap: .group, padding: .group, align: .center, fill) {
        spacer()
        ui.EmptyState("What can I do for you?", icon: .sparkles, inline: true)
        row(gap: .tight, wrap: true, distribute: .center) {
            for idea in ideas() {
                ui.Chip(idea, icon: .sparkles) {
                    on press: ask(a, RichText(idea))
                }
            }
        }
        spacer()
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

/// Setting up the model the assistant answers with, in the window itself: signing in to an account
/// the person already pays for, or keeping an API key. Everything is kept where Settings keeps it,
/// through the same actions, and Settings has every other choice.
view setup(a: Assistant, p: models.ModelProviders) {
    state sign_in: Text = ""
    state sign_in_code: Text = ""
    state sign_in_page: Text = ""
    state key: Text = ""
    state note: Text = ""
    let keyless = p.providers.find(x -> not x.signs_in and not x.configured)
    ui.Scroll(fill_height: true) {
        stack(gap: .group, padding: .group, align: .center, fill: 1.0) {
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
            if sign_in != "" {
                stack(gap: .related, align: .center) {
                    if sign_in_page != "" {
                        ui.Link(sign_in_page, label: "Open the sign-in page")
                    }
                    if sign_in_code != "" {
                        row(gap: .related, align: .center) {
                            ui.Text("Enter this code there:", role: .caption)
                            ui.Text(sign_in_code, role: .code)
                        }
                    }
                    row(gap: .related, align: .center) {
                        ui.Button("I've signed in", role: .primary) {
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
                        ui.Button("Cancel") {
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
                stack(gap: .related, align: .center) {
                    ui.Button("Sign in with ChatGPT", icon: .fingerprint, role: .primary) {
                        on press: {
                            let step = models.begin_sign_in(using: .subscription)
                            set(sign_in, step.sign_in)
                                .then(set(sign_in_code, step.code))
                                .then(set(sign_in_page, step.page))
                                .then(set(note, ""))
                        }
                    }
                    ui.Button("Sign in with GitHub Copilot", icon: .fingerprint) {
                        on press: {
                            let step = models.begin_sign_in(service: "github-copilot")
                            set(sign_in, step.sign_in)
                                .then(set(sign_in_code, step.code))
                                .then(set(sign_in_page, step.page))
                                .then(set(note, ""))
                        }
                    }
                    if not p.presets.is_empty() {
                        ui.MenuButton("Use an API key", icon: .key) {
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
                    ui.Button(
                        "More choices in Settings",
                        icon: .settings,
                        role: .plain,
                        size: .small,
                    ) {
                        on press: open_model_settings(a)
                    }
                }
            }
            spacer()
        }
    }
}
