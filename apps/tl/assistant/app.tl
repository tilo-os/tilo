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
    if let who = chat.assistant_member(workspace.agents) {
        chat.write_to(chat.conversations, who, body)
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
/// none, and the conversation with it once it has.
view window(a: Assistant) {
    let p = models.models
    ui.NavShell(content_kind: .page, title: std.say("Assistant")) {
        content: {
            if not has_model(p) {
                setup(a, p)
            } else {
                std.readable(
                    of: workspace.agents,
                    message: "The workspace's agents could not be read",
                ) {
                    match chat.assistant_member(workspace.agents) {
                        .some(who) => conversation(a, who),
                        .none => making(a),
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
        ui.EmptyState("What can I do for you?", icon: .sparkles)
        row(gap: .tight, wrap: true, distribute: .center) {
            for idea in ideas() {
                ui.Chip(idea, icon: .sparkles) {
                    on press: ask(a, RichText(idea))
                }
            }
        }
    }
}

/// What the welcome offers to ask first.
fn ideas() -> List<Text> {
    [
        std.say("What's on my plate today?"),
        std.say("Write a note with my ideas for this week"),
        std.say("What changed in the workspace lately?"),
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
                        )
                        ui.Button("Use this key", role: .primary) {
                            on press: models
                                .set_key(
                                    provider: provider.id,
                                    key: key,
                                )
                                .then(set(key, ""))
                        }
                    }
                    ui.Button("Choose another way", role: .plain, size: .small) {
                        on press: models.remove_provider(provider: provider.id)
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
                        }
                    }
                    ui.Button("Sign in with GitHub Copilot", icon: .fingerprint) {
                        on press: {
                            let step = models.begin_sign_in(service: "github-copilot")
                            set(sign_in, step.sign_in)
                                .then(set(sign_in_code, step.code))
                                .then(set(sign_in_page, step.page))
                        }
                    }
                    if not p.presets.is_empty() {
                        ui.MenuButton("Use an API key", icon: .key) {
                            for preset in p.presets {
                                ui.MenuItem(preset.name) {
                                    on choose: models.add_preset(preset: preset.preset)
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
