app so.tilo.chat "Chat" (
    icon: .message_square,
    category: .network,
    tagline: "Workspaces for messages, calls and shared work",
    keywords: ["messenger", "instant messaging", "conversation", "assistant", "personal assistant", "my agent", "main chat", "sub-agents", "supervision", "ai", "llm", "bot", "ai assistant", "copilot", "search the web", "look up online", "read a web page", "assistent", "ki", "künstliche intelligenz", "kuenstliche intelligenz", "helfer", "websuche", "internetsuche", "seite abrufen", "unterhaltung", "plaudern", "gespräch", "gespraech", "kommunikation", "nachrichtendienst"],
    previously: so.tilo.lang.chat,
    splash_budget: 250,
)

use tilo.workspace as workspace
use tilo.actions as actions
use tilo.invocations as invocations
use so.tilo.settings.sections as settings
use so.tilo.device as device
use so.tilo.session as session

/// The workspace's conversations in the sidebar's order: channels outside any category, the
/// categories each with its own, and the direct messages, in the list as people. Beside them,
/// how kinds of work are done here: the workspace's skills, which its people write and its
/// agents read before they start.
type Conversations {
    channels: Collection<Category | TextChannel | VoiceChannel | Direct>
    skills: Collection<Skill>
    /// What each person is writing in a conversation and has not sent. A draft is read by its
    /// author alone, so a change to it is never news to the conversation: nobody else sees that
    /// someone is half-way through a message.
    drafts: Collection<Draft>
    /// The reports filed about a person rather than one of their messages, for the workspace's
    /// moderators.
    reports: Collection<Report>
    /// Why the last try at making the workspace's assistant made none, in a sentence for the
    /// person: empty once one is made.
    assistant_trouble: Text = ""
    /// The voice channel a window was asked to join from outside Chat (the shell's roster, a
    /// script), by the channel's id: the window that comes up showing that channel joins its call
    /// and takes the ask back. Joining is the system's call step, which only a window takes, so
    /// the ask waits here for one rather than being acted on where it was made.
    join_ask: Text = ""
}

root conversations: Conversations

device root hearing: Hearing

/// What a window of Chat was asked to do in a call from outside it. A call step is only ever
/// taken from a window, so a step asked for here waits on this device until a window shows the
/// channel its call is held on, and is taken back as it is taken. It is the device's own, as
/// hearing is: another device of the person keeps its own.
type Calling {
    asks: Collection<CallAsk>
}

/// The step a window of a call is asked to take.
enum WantedStep {
    /// Join the call.
    join
    /// Join it with the camera on.
    join_video
    /// Leave it.
    leave
    /// Turn the microphone off.
    mute
    /// Turn it back on.
    unmute
    /// Hear nothing and be heard by no one.
    deafen
    /// Hear the call again.
    undeafen
    /// Show the camera.
    camera_on
    /// Stop showing it.
    camera_off
    /// Share this device's screen.
    share_screen
    /// Stop sharing it.
    stop_sharing_screen
    /// Send the microphone from another input.
    input
}

/// One step a call's window was asked to take, and the step's own argument.
type CallAsk {
    /// The voice channel whose call it is, by its id.
    channel: Text
    /// The step.
    step: WantedStep
    /// What the step names besides itself: the microphone or camera an `input` step sends
    /// from, empty for every other step.
    value: Text = ""
}

device root calling: Calling

/// A named group of channels in the sidebar.
type Category {
    name: Text
    /// The server's channels.
    channels: Collection<TextChannel | VoiceChannel>
    /// The outside service this conversation is carried to, as its people read it ("Discord");
    /// empty for one that stays here.
    service: Text = ""
    /// Its id there, when a bridge carries it: the channel, category or conversation there.
    outside_id: Text = ""
}

/// A place to talk live: joining it puts the person in its call, the system's, with whoever else
/// joined. Who is in it is the call's presence, never stored; who may speak or listen is the
/// workspace's.
type VoiceChannel {
    name: Text
    /// The outside service this conversation is carried to, as its people read it ("Discord");
    /// empty for one that stays here.
    service: Text = ""
    /// Its id there, when a bridge carries it: the channel, category or conversation there.
    outside_id: Text = ""
}

/// How this device plays each person it hears in a call: their level, and whether the person
/// silenced them, which keeps the level for when they hear them again. It is the device's own:
/// nobody else's call changes, and another device of the person keeps its own.
type Hearing {
    people: Collection<Heard>
}

/// How this device plays one person in a call.
type Heard {
    who: Actor
    /// In percent of as they arrive, up to twice as loud.
    percent: Int = 100
    /// Not played at all, whatever the level.
    silenced: Bool = false
}

/// Messages in one stream; any message can start a thread. A post is a change of its channel,
/// so it is unseen to everyone but its author: Chat's Unread place counts the conversations
/// holding one.
type TextChannel {
    name: Text
    topic: Text
    /// What has been said here so far, in a few paragraphs, as an agent last wrote it down: what
    /// a turn reads in place of the messages it summarizes. Empty until one is written.
    summary: Text = ""
    messages: Collection<Message>
    /// The threads its messages started, each the one a message's `thread` names.
    /// TODO(language): an owned `Option<Thread>` on the message; a reference needs a home.
    threads: Collection<Thread>
    /// The reports filed about its messages, for the workspace's moderators.
    reports: Collection<Report>
    /// Whether the channel is set aside: it keeps every message and its place in the sidebar is
    /// gone until it is restored. Search still finds it, so restoring it is a press there.
    archived: Bool = false
    /// The outside service this conversation is carried to, as its people read it ("Discord");
    /// empty for one that stays here.
    service: Text = ""
    /// Its id there, when a bridge carries it: the channel, category or conversation there.
    outside_id: Text = ""

    search {
        kind conversation
    }
}

/// Who wrote a message somewhere else, as that place shows them: a bridge's generic outside
/// author, never one service's shape.
type OutsideAuthor {
    /// The name they go by there.
    name: Text
    /// The address of their picture there, empty for none.
    avatar: Text = ""
    /// What the place they wrote from is called, as its people read it ("Discord").
    service: Text = ""
    /// The person here who linked that account to themselves, when one did: the message wears
    /// their face and colour beside the account's name, so the workspace sees who it is.
    member: Option<Actor> = .none
}

/// A window shared live into a conversation, as a message refers to it. The share is the shell's:
/// the session shares the window with the workspace (`device.shares`), every member's shell shows
/// it as the window it is, and this names it so the conversation shows it again where it was
/// posted. What the window was called and whose app it is are kept as it was shared, so a share
/// that ended still says what it was.
type LiveShare {
    /// The shared window, by the key the shell's windows and shares name it with.
    window: Text
    /// The workspace it is shared in, by its key.
    workspace: Text = ""
    /// What the window was called when it was shared.
    title: Text = ""
    /// The app whose window it is, as people know it, and its mark.
    app_name: Text = ""
    icon: Text = ""
    /// Whether the members viewing it may control it, as its sharer set the share.
    can_edit: Bool = false
    /// Whether its sharer stopped sharing it.
    ended: Bool = false
}

/// A picture a message from outside carries in its words: a custom emoji of that service.
type OutsideEmoji {
    name: Text
    /// The address of its picture.
    picture: Text
}

/// A message. Who wrote it, when, and its edits come from the log.
type Message {
    body: RichText (readonly)
    /// The message this one answers inline, quoted above it.
    reply_to: Option<Message>
    /// The side conversation branched off this message.
    thread: Option<Thread>
    /// What a message says, in a message kept as parts rather than as rich text: its pieces, as
    /// it was written.
    parts: Collection<Part>
    /// Whether it is pinned to its channel, which search finds.
    pinned: Bool = false
    /// The agent's turn that wrote it: the id of the `#answer` invocation it answers in, which
    /// Stop cancels and whose steps, questions and cost are the turn's. Empty for a message a
    /// person wrote.
    turn: Text = ""
    /// What the agent's model reasoned while it wrote this answer, as its provider shows it:
    /// written beside the answer as it comes, and folded under it. Empty for a message a person
    /// wrote, or a model that shows no reasoning.
    reasoning: Text = ""
    /// Who reacted, by emoji.
    reactions: Map<Set<Actor>>
    /// A view the message sends, as its sender had it among their views: a reader adds it to
    /// their own views, and its author is whoever sent the message. Empty for a message that
    /// sends none.
    sent_view: Text
    /// A window its sender shares live: the shell's own share of it, which the conversation shows
    /// where the message stands. None for a message that shares no window.
    live_share: Option<LiveShare> = .none
    /// Who wrote it, when it was written somewhere else: as that place shows them, with the
    /// picture they wear there and the service's name. None for a message written here.
    outside: Option<OutsideAuthor> (readonly) = .none
    /// The pictures its words carry from where it was written: that service's custom emoji,
    /// each drawn by the address it gives.
    outside_emoji: Collection<OutsideEmoji>
    /// Who wrote it where it was written, as that place named them, for a message carried over
    /// from the native Chat or relayed from another service: its own history names whoever
    /// carried or relayed it.
    by: Text (readonly) = ""
    /// Where a message carried or relayed here was written.
    written_in: Text (readonly) = "the native Chat"
    /// When it was written there, in milliseconds since 1970; 0 for a message written here.
    written: Int = 0
    /// The reactions it had in the native Chat, each emoji with how many reacted with it: who
    /// reacted there is not carried, since this app names people only as its own members.
    reacted: Text = ""
    /// What people gave it where it was written, for a message relayed here from another
    /// service: each emoji, who gave it there, and the name that place shows for them. Kept
    /// apart from `reactions`, which holds this app's members, and shown under their name there.
    relayed_reactions: Collection<RelayedReaction>
    /// The files it carries, handed over with it: what a bridge relays from another service, and
    /// what anyone sends with a message.
    attachments: Collection<Attached>

    search {
        kind message
        filter pinned (icon: .pin)
    }
}

/// One person's report of a message to the workspace's moderators, kept by the conversation
/// the message is in so it outlives the message: who filed it is its history's. It names who
/// reported whom, so only its reporter and the workspace's moderators read it, whoever
/// moderates when it is read; everyone else reading the conversation sees no report at all.
type Report (readers: author and moderator) {
    /// The message reported; none once it was deleted.
    message: Option<Message>
    /// Who wrote the reported message.
    person: Option<Actor> (readonly)
    /// What the message said when it was reported, read again after it was deleted.
    said: Text
    /// Why, in the reporter's words.
    reason: Text
    /// What a moderator, or the workspace's moderation agent, decided about it: empty while it
    /// is open.
    decision: Text (readonly) = ""
    /// Why a moderator overturned that decision, which opens the report again: empty while the
    /// decision stands. Who decided and who overturned, and when, are the report's history.
    overturned: Text = ""
    /// The decision banned the person from the workspace: overturning it lets them back in.
    banned: Bool (readonly) = false
}

/// A separate conversation within a channel or a direct conversation.
type Thread {
    name: Text
    /// What has been said here so far, in a few paragraphs, as an agent last wrote it down: what
    /// a turn reads in place of the messages it summarizes. Empty until one is written.
    summary: Text = ""
    messages: Collection<Message>
    archived: Bool = false
    /// The reports filed about its messages, for the workspace's moderators.
    reports: Collection<Report>
}

/// A private conversation between people of the workspace, in the same message model as a
/// channel: the person who opened it and the one they opened it with, or one person alone for
/// their notes to self. Only its `people` read it and what it holds; no other member does, the
/// workspace's owner included. Its place in the sidebar is the other person's row
/// (`ui.NavItem(person: ...)`).
type Direct (readers: people) {
    name: Text
    /// Who is in it.
    people: Set<Actor>
    /// The one person an earlier version kept it with, before it said who is in it: what its
    /// migration reads (`carry_direct_people`).
    person: Actor
    /// What has been said here so far, in a few paragraphs, as an agent last wrote it down: what
    /// a turn reads in place of the messages it summarizes. Empty until one is written.
    summary: Text = ""
    messages: Collection<Message>
    threads: Collection<Thread>
    /// The reports filed about its messages, for the workspace's moderators.
    reports: Collection<Report>
    /// The outside service this conversation is carried to, as its people read it ("Discord");
    /// empty for one that stays here.
    service: Text = ""
    /// Its id there, when a bridge carries it: the channel, category or conversation there.
    outside_id: Text = ""

    search {
        kind conversation
        people people
    }
}

/// What a person is writing in a conversation and has not sent. The composer binds its `body`, so
/// what is typed survives the window and reaches the person's other devices; the send that makes
/// the message empties it. A draft is read by its author alone (`readers: author`), so a
/// half-written message is theirs until it goes.
type Draft (readers: author) {
    /// The conversation it is written in: a channel, a thread or a direct conversation.
    conversation: TextChannel | Thread | Direct
    /// What the person is writing: the composer's field, read out as the message it becomes.
    body: RichText (label: "Message")
    /// The files it will carry, in the order they were chosen: the system's chooser adds them,
    /// the composer draws them, and the send that makes the message takes them onto it.
    files: List<File>
}

/// A file a message carries, as the place it was copied from keeps it: its name, what it is, how
/// many bytes, and the address of its content.
type Attached {
    name: Text
    media: Text
    size: Int = 0
    /// The address its bytes read at: `tilo-blob://<hash>`.
    blob: Text
}

/// A reaction someone gave a message where it was written, relayed here with the message: its
/// emoji, the account there that gave it, and the name that place shows for them.
type RelayedReaction {
    emoji: Text
    /// Who gave it there, as the relay names them: the service and the account (`discord/3001`).
    persona: Text (readonly)
    /// The name that place shows for them.
    by: Text (readonly)
}

/// A piece of a message kept as parts rather than as rich text: its text, or a block's source.
type Part {
    /// Whether the piece is text or a block's source.
    kind: Text merge register
    body: Text
}

/// How one kind of work is done in this workspace: what a person writes down once, and what an
/// agent reads before it starts that work.
/// Carries a conversation to an outside service: its name as people read it ("Discord") and
/// the id it has there. The bridge's own actions keep what joins the two sides; this is what
/// every view reads to show the place a conversation is also said in.
action bridge(
    c: TextChannel | VoiceChannel | Category | Direct,
    service: Text,
    outside_id: Text = "",
) {
    require service.trim() != "" "Say which service carries the conversation"
    match c {
        ch: TextChannel => {
            ch.service = service.trim()
            ch.outside_id = outside_id
        }
        v: VoiceChannel => {
            v.service = service.trim()
            v.outside_id = outside_id
        }
        category: Category => {
            category.service = service.trim()
            category.outside_id = outside_id
        }
        d: Direct => {
            d.service = service.trim()
            d.outside_id = outside_id
        }
    }
}

/// Keeps a conversation here: no service carries it any more.
action unbridge(c: TextChannel | VoiceChannel | Category | Direct) {
    match c {
        ch: TextChannel => {
            ch.service = ""
            ch.outside_id = ""
        }
        v: VoiceChannel => {
            v.service = ""
            v.outside_id = ""
        }
        category: Category => {
            category.service = ""
            category.outside_id = ""
        }
        d: Direct => {
            d.service = ""
            d.outside_id = ""
        }
    }
}

type Skill (untitled: "New skill") {
    /// What it is called, in a few words: what an agent names it by.
    name: Text
    /// The kind of work it is for, in a sentence or two: when it applies.
    work: Text
    /// How that work is done here.
    how: Text
    /// The form the result takes; empty when it has no fixed form.
    form: Text = ""
    /// The model the work is done with, as `provider/model`; empty for the person's choice for
    /// the kind of work.
    model: Text = ""
    /// Results the person accepted and rejected, oldest first: how the work is done, shown by
    /// what came of it.
    examples: Collection<Example>
}

/// A result a person accepted or rejected, kept with its skill as an example of how that work is
/// done: more like this, or less like this.
type Example {
    /// The result, or the part of it that is meant.
    text: Text
    /// Whether the person accepted it (more like this) or rejected it (less like this).
    accepted: Bool
    /// What the person said about it; empty when they said nothing more.
    note: Text = ""
    /// When it was kept where this skill came from, in milliseconds since 1970; 0 for one kept
    /// here, which the skill's history says when.
    at: Int = 0
}

default view sidebar for Conversations

default view channel for TextChannel

default view direct for Direct

default view thread for Thread

default view voice for VoiceChannel

row view channel_summary for TextChannel

row view direct_summary for Direct

row view category_summary for Category

row view voice_summary for VoiceChannel

place view turn for Message

row view message_summary for Message

default view skill for Skill

row view skill_row for Skill

/// Adds a text channel to the sidebar, under `category` when it is given and about `topic` when
/// that is.
primary action new_channel(
    all: Conversations,
    name: Text = std.say("new-channel"),
    topic: Text = "",
    category: Option<Category> = .none,
) -> TextChannel (icon: .plus, label: "New channel", did: "made a channel") {
    let made = TextChannel(name: name, topic: topic)
    if let c = category { c.channels.insert(made) } else { all.channels.insert(made) }
}

/// Adds a category to the sidebar.
action new_category(all: Conversations, name: Text = std.say("New category")) -> Category (
    icon: .folder_plus,
    label: "New category",
    did: "made a category",
) {
    require not name.trim().is_empty() "Name the category"
    all.channels.insert(Category(name: name))
}

/// Adds a voice channel to the sidebar, under `category` when it is given.
action new_voice_channel(
    all: Conversations,
    name: Text = std.say("Voice"),
    category: Option<Category> = .none,
) -> VoiceChannel (icon: .volume_2, label: "New voice channel", did: "made a voice channel") {
    let made = VoiceChannel(name: name)
    if let c = category { c.channels.insert(made) } else { all.channels.insert(made) }
}

/// Asks a window of Chat to join the call held on the voice channel `channel`, by the id
/// presence names: what the shell's roster, a script or the palette runs to bring this device
/// into the call a person is in. It answers the channel, so the window that comes up for the
/// ask shows it, and the showing takes the call. The ask waits on the conversations
/// ([`Conversations.join_ask`]), since only a window takes a call step.
action join_voice_channel(all: Conversations, channel: Text) -> VoiceChannel (
    icon: .phone,
    label: "Join the call",
) {
    require channel.trim() != "" "Say which call to join"
    require voice_named(all, channel.trim()) != .none "The workspace has no voice channel {channel.trim()}"
    let key = channel.trim()
    let found = voice_named(all, key) ?? VoiceChannel(name: key)
    all.join_ask = key
    found
}

/// Takes back the join a window answered ([`Conversations.join_ask`]): the call it joined needs
/// no second window to join it again.
action call_joined(all: Conversations) {
    all.join_ask = ""
}

/// The voice channel `key` names, in the sidebar or under a category; `.none` for one this
/// workspace has not. `key` is the id presence names a call by: the record's own item, which is
/// the end of the id a view reads it by.
fn voice_named(all: Conversations, key: Text) -> Option<VoiceChannel> {
    all.channels
        .flat_map(
            x -> match x {
                v: VoiceChannel => if v.id() == key or v.id().ends_with("/{key}") {
                    [v]
                } else { [] },
                c: Category => c.channels.flat_map(
                    y -> match y {
                        v: VoiceChannel => if v.id() == key or v.id().ends_with("/{key}") {
                            [v]
                        } else { [] },
                        ch: TextChannel => [],
                    },
                ),
                ch: TextChannel => [],
                d: Direct => [],
            },
        )
        .first()
}

/// Whether `v` is the call a window was asked to join ([`Conversations.join_ask`]).
fn join_asked(all: Conversations, v: VoiceChannel) -> Bool {
    all.join_ask != "" and (v.id() == all.join_ask or v.id().ends_with("/{all.join_ask}"))
}

/// Asks the window showing this voice channel to join its call: the shell's roster, a script or
/// a palette runs this to bring this device into the call. Joining is the system's call step,
/// which only a window takes, so the ask waits on this device ([`Calling.asks`]) until a window
/// shows the channel, and is taken back as it is taken.
action join(v: VoiceChannel) (icon: .phone, label: "Join call", did: "joined a call") {
    ask_call(v, step: .join)
}

/// Asks the window showing this voice channel to leave its call.
action leave(v: VoiceChannel) (icon: .phone_off, label: "Leave call", did: "left a call") {
    ask_call(v, step: .leave)
}

/// Asks the window showing this voice channel to turn the microphone off.
action mute(v: VoiceChannel) (
    icon: .mic_off,
    label: "Mute",
    key: "Ctrl+Shift+M",
    did: "muted a call",
) {
    ask_call(v, step: .mute)
}

/// Asks the window showing this voice channel to turn the microphone back on.
action unmute(v: VoiceChannel) (icon: .mic, label: "Unmute", did: "unmuted a call") {
    ask_call(v, step: .unmute)
}

/// Asks the window showing this voice channel to hear nothing of its call and be heard by no
/// one, which also mutes the microphone.
action deafen(v: VoiceChannel) (icon: .volume_x, label: "Deafen", did: "deafened a call") {
    ask_call(v, step: .deafen)
}

/// Asks the window showing this voice channel to hear its call again.
action undeafen(v: VoiceChannel) (icon: .headphones, label: "Undeafen", did: "undeafened a call") {
    ask_call(v, step: .undeafen)
}

/// Asks the window showing this voice channel to show the camera in its call.
action camera_on(v: VoiceChannel) (
    icon: .video,
    label: "Turn camera on",
    did: "turned a camera on",
) {
    ask_call(v, step: .camera_on)
}

/// Asks the window showing this voice channel to stop showing the camera in its call.
action camera_off(v: VoiceChannel) (
    icon: .video_off,
    label: "Turn camera off",
    did: "turned a camera off",
) {
    ask_call(v, step: .camera_off)
}

/// Asks the window showing this voice channel to share this device's screen in its call.
action share_screen(v: VoiceChannel) (
    icon: .screen_share,
    label: "Share screen",
    did: "shared a screen",
) {
    ask_call(v, step: .share_screen)
}

/// Asks the window showing this voice channel to stop sharing this device's screen.
action stop_sharing_screen(v: VoiceChannel) (
    icon: .screen_share,
    label: "Stop sharing screen",
    did: "stopped sharing a screen",
) {
    ask_call(v, step: .stop_sharing_screen)
}

/// Sends this device's microphone in the call held on `v` from the input `input`, as the call's
/// own chooser lists it. The window showing the channel takes it, as every call step is taken.
action select_input(v: VoiceChannel, input: Text) (icon: .mic, label: "Select microphone") {
    require input.trim() != "" "Say which microphone to use"
    ask_call(v, step: .input, value: input)
}

/// What this device is doing in the call held on `v`, in a sentence: who is in it, and whether
/// the person looking is. It reads the call's presence, as the call's tiles do, never a record.
action call_status(v: VoiceChannel) -> Text (icon: .info, label: "Call status") {
    let people = call_members(v)
    if people.any(m -> m.mine) {
        std.say("In the call with {people.len() - 1} others")
    } else if people.is_empty() {
        std.say("Nobody is in the call")
    } else {
        std.say("{people.len()} in the call, and you are not")
    }
}

/// Starts the workspace's call: joins the first voice channel in the sidebar, making one called
/// "Voice" when the workspace has none. A call is a voice channel's, so nothing else is made.
action start_call(all: Conversations) -> VoiceChannel (
    icon: .phone,
    label: "Start a call",
    did: "started a call",
) {
    let v = first_voice(all) ?? new_voice_channel(all, name: std.say("Voice"))
    ask_call(v, step: .join)
    v
}

/// Starts the workspace's call with the camera on: joins as [`start_call`] does, and turns the
/// camera on as the call comes up.
action start_video_call(all: Conversations) -> VoiceChannel (
    icon: .video,
    label: "Start a video call",
    did: "started a video call",
) {
    let v = first_voice(all) ?? new_voice_channel(all, name: std.say("Voice"))
    ask_call(v, step: .join_video)
    v
}

/// The first voice channel in the sidebar, outside any category first, as [`start_call`] joins
/// it: none when the workspace has no voice channel.
fn first_voice(all: Conversations) -> Option<VoiceChannel> {
    all.channels
        .flat_map(
            x -> match x {
                v: VoiceChannel => [v],
                c: Category => c.channels.flat_map(
                    y -> match y {
                        v: VoiceChannel => [v],
                        ch: TextChannel => [],
                    },
                ),
                ch: TextChannel => [],
                d: Direct => [],
            },
        )
        .first()
}

/// Asks this device to take `step` in the call held on `v`, unless it is already asked: the
/// window showing the channel takes it, clears it, and takes no second copy.
action ask_call(v: VoiceChannel, step: WantedStep, value: Text = "") (
    icon: .phone,
    label: "Ask for a call step",
    did: "asked for a call step",
) {
    let key = v.id()
    if not calling.asks.any(a -> a.channel == key and a.step == step and a.value == value) {
        calling.asks.insert(CallAsk(channel: key, step: step, value: value))
    }
}

/// The step a window takes for `a`, as the system's call step it names.
fn call_step(v: VoiceChannel, a: CallAsk) -> Action {
    if a.step == .join {
        join_call(v)
    } else if a.step == .join_video {
        join_call(v).then(camera_call(v, true))
    } else if a.step == .leave {
        leave_call(v)
    } else if a.step == .mute {
        mute_call(v, true)
    } else if a.step == .unmute {
        mute_call(v, false)
    } else if a.step == .deafen {
        deafen_call(v, true)
    } else if a.step == .undeafen {
        deafen_call(v, false)
    } else if a.step == .camera_on {
        camera_call(v, true)
    } else if a.step == .camera_off {
        camera_call(v, false)
    } else if a.step == .share_screen {
        screen_call(v, true)
    } else if a.step == .stop_sharing_screen {
        screen_call(v, false)
    } else { select_call_input(v, a.value) }
}

/// Takes an ask back once a window has taken its step, so no second window takes it again.
action call_asked(c: Calling, a: CallAsk) {
    c.asks.remove(a)
}

/// Starts a skill, called `name`. What it is for and how its work is done are written on its
/// page, or by an agent told to share the guidance with the workspace.
action new_skill(all: Conversations, name: Text = "") -> Skill (icon: .plus, label: "New skill") {
    require name == "" or not all.skills.any(s -> s.name == name) "The workspace already has a skill called {name}"
    all.skills.insert(Skill(name: name))
}

/// Corrects a skill: only what is given changes, and what is left out stays as it is.
action correct_skill(
    s: Skill,
    name: Text = s.name,
    work: Text = s.work,
    how: Text = s.how,
    form: Text = s.form,
    model: Text = s.model,
) (icon: .pencil, label: "Correct skill") {
    require name == ""
        or name == s.name
        or not conversations.skills.any(other -> other != s and other.name == name) "The workspace already has a skill called {name}"
    s.name = name
    s.work = work
    s.how = how
    s.form = form
    s.model = model
}

/// Forgets a skill: no later turn reads it.
action forget_skill(s: Skill) (icon: .trash_2, label: "Forget skill") {
    conversations.skills.remove(s)
}

/// Keeps an example of a skill: a result the person accepted (more like this) or rejected (less
/// like this), with what they said about it. The same result said again is that example, moved
/// newest, and a skill keeps its newest twelve.
action keep_example(s: Skill, text: Text, accepted: Bool, note: Text = "") (
    icon: .bookmark,
    label: "Keep an example",
) {
    require text.trim() != "" "An example says what the result was"
    let text = text.trim()
    let note = note.trim()
    if let known = s.examples.find(e -> e.text == text) {
        known.accepted = accepted
        known.note = note
        if let last = s.examples.last() {
            if last != known { s.examples.move(known, after: last) }
        }
    } else {
        s.examples.insert(Example(text: text, accepted: accepted, note: note))
        if s.examples.len() > 12 {
            if let first = s.examples.first() { s.examples.remove(first) }
        }
    }
}

/// Takes an example out of a skill.
action drop_example(s: Skill, example: Example) (icon: .trash_2, label: "Remove the example") {
    s.examples.remove(example)
}

/// The direct conversations an earlier version kept with one person alone (`person`), which
/// every member could read: in each are that person and whoever opened it, as its history says.
/// One no person opened (its maker is not known, or was software) is read by that person alone,
/// never by everyone.
migration action carry_direct_people(all: Conversations) {
    for item in all.channels {
        match item {
            c: Category => {}
            ch: TextChannel => {}
            v: VoiceChannel => {}
            d: Direct => {
                if d.people.is_empty() {
                    d.people.add(d.person)
                    if let opener = created(d)?.who {
                        if opener.kind() == .person { d.people.add(opener) }
                    }
                }
            }
        }
    }
}

/// Who is in a direct conversation `opener` opens with `who`: the two of them, or `opener` alone
/// for their notes to self.
fn people_of(opener: Actor, who: Actor) -> List<Actor> {
    if opener == who { [opener] } else { [opener, who] }
}

/// Whether `people` are the people of `d`, each once, in any order.
fn same_people(d: Direct, people: List<Actor>) -> Bool {
    d.people.len() == people.len() and people.all(p -> d.people.contains(p))
}

/// Who of `d`'s people is not `me`: the person the conversation is with, none for notes to self.
fn other_in(d: Direct, me: Actor) -> Option<Actor> {
    d.people.filter(p -> p != me).first()
}

/// The native reactions `keys` (each its emoji, then who reacted) as words: each emoji and how
/// many reacted with it, in the order they were first used.
fn reactions_said(keys: List<Text>) -> Text {
    said_from(keys.map(k -> emoji_of(k)), 0, [])
}

/// [`reactions_said`] of `emoji` from the `at`th, past the emoji already `told`.
fn said_from(emoji: List<Text>, at: Int, told: List<Text>) -> Text {
    if let e = emoji.at(at) {
        if told.contains(e) {
            said_from(emoji, at + 1, told)
        } else {
            let here = "{e} {emoji.count(x -> x == e)}"
            let rest = said_from(emoji, at + 1, [told, [e]].flat_map(x -> x))
            if rest == "" { here } else { "{here}  {rest}" }
        }
    } else { "" }
}

/// The emoji a native reaction's key names: what stands before its first separator. The key
/// ends in who reacted, written in hex, after the last one.
fn emoji_of(key: Text) -> Text {
    let unhexed = without_hex(key)
    let separator = unhexed.slice(unhexed.len() - 1, unhexed.len())
    key.split(separator).first() ?? key
}

/// `key` without the hex digits it ends in.
fn without_hex(key: Text) -> Text {
    if key.len() > 0 and "0123456789abcdef".contains(key.slice(key.len() - 1, key.len())) {
        without_hex(key.slice(0, key.len() - 1))
    } else { key }
}

/// Files a problem report, what someone ran into while using Tilo, in the workspace's #feedback
/// channel, which the first report opens.
///
/// The people who read the reports there answer, react and start a thread under one as under any
/// message. The channel is made under one key on every device, so reports filed apart open one.
///
/// A report carries a recording of what happened where one was kept (Capture's last half minute,
/// or any recording the person chose): it rides on the message as its file, and the report's row
/// offers to replay it. What else it carries (a picture of the window it is about) rides after it.
action report_problem(
    all: Conversations,
    body: RichText,
    recording: Option<File> = .none,
    attachments: List<File> = [],
) -> Message (icon: .flag, label: "Report a problem", did: "reported a problem") {
    require not body.is_empty() "Say what went wrong first"
    require recording_shown(recording) "A recording is a video"
    send(
        all.channels.insert(TextChannel(name: "feedback"), key: "feedback"),
        body,
        attachments: [if let r = recording { [r] } else { [] }, attachments].flat_map(x -> x),
    )
}

/// Whether a report's recording is one, a video, or the report carries none.
fn recording_shown(recording: Option<File>) -> Bool {
    if let r = recording { r.media.starts_with("video/") } else { true }
}

/// Opens the direct message between the invoker and `who`, in the sidebar, or the one already
/// open between the two of them: two people have one conversation, not a new empty one each
/// time. With yourself it is your notes to self. A person is someone of the workspace: one who
/// is not in it is refused, since no one but its members reads what is written here. A
/// Shortcut's run opens its person's conversation: it writes for them.
action message_person(all: Conversations, who: Actor) -> Direct (
    icon: .message_circle,
    label: "Message",
) {
    require in_workspace(who, invoker.principal()) "{who.name() ?? phrase("tilolang-unnamed-member")} is not in this workspace"
    let people = people_of(invoker.principal(), who)
    if let d = direct_of(all, people) {
        return d
    }
    // Named by its people, so two devices opening it apart, offline, open the same one.
    let key = people.map(p -> p.id()).sort_by(x -> x).join(",")
    let d = all.channels.insert(
        Direct(name: who.name() ?? phrase("tilolang-unnamed-member")),
        key: "direct:{key}",
    )
    // Its fields written, so the resource holds the conversation from its first press: an item
    // stored by its id alone is found only once it says something.
    d.name = who.name() ?? phrase("tilolang-unnamed-member")
    for p in people {
        d.people.add(p)
    }
    d
}

/// Starts a separate chat with `who`, under the same membership as their direct conversation.
action new_direct_thread(
    all: Conversations,
    who: Actor,
    name: Text = std.say("New chat"),
) -> Thread (icon: .plus, label: "New chat") {
    let d = message_person(all, who)
    let title = if name.trim() == "" { std.say("New chat") } else { name.trim() }
    let thread = d.threads.insert(Thread(name: title))
    prepare_thread_draft(all, thread)
    thread
}

/// Concise automatic title derived from the first prompt of a fresh chat thread.
fn auto_thread_title(t: Thread, me: Actor, raw: Text) -> Text {
    let own = match assistant_member(workspace.agents) {
        .none => false,
        .some(who) => match direct_of(conversations, people_of(me, who)) {
            .none => false,
            .some(d) => d.threads.any(thread -> thread == t),
        },
    }
    if not own {
        return ""
    }
    let first_line = (raw.split("\n").first() ?? raw).trim()
    if first_line.len() > 48 { "{first_line.slice(0, 47).trim()}…" } else { first_line }
}

/// An agent needs a current membership grant, even when no members are listed.
/// Previews without a membership reading can still use their sample people.
fn in_workspace(who: Actor, me: Actor) -> Bool {
    if who.kind() == .agent {
        return workspace.members.people.contains(who)
    }
    who.kind() != .person
        or who == me
        or workspace.members.people.is_empty()
        or workspace.members.people.contains(who)
}

/// The direct conversation between the invoker and `who`, none while the two of them have none:
/// what an agent, a script or another app reads to find it, opening and making nothing. With
/// yourself it is your notes to self.
action conversation_with(all: Conversations, who: Actor) -> Option<Direct> (
    icon: .message_circle,
    label: "Conversation with",
) {
    direct_of(all, people_of(invoker.principal(), who))
}

/// The direct conversation of `people`, each once, none while they have none.
fn direct_of(all: Conversations, people: List<Actor>) -> Option<Direct> {
    for item in all.channels {
        match item {
            c: Category => {}
            ch: TextChannel => {}
            v: VoiceChannel => {}
            d: Direct => {
                if same_people(d, people) {
                    return d
                }
            }
        }
    }
    .none
}

/// How many messages of a direct conversation the person asking has not read: the number its row
/// shows beside the other person, and what an agent or a script reads of it.
action unread_count(d: Direct) -> Int (icon: .mail, label: "Unread") {
    unread_of(d)
}

/// How many of `d`'s messages the person looking has not seen: those from the first they have
/// not ([`first_unseen`]) to the last.
fn unread_of(d: Direct) -> Int {
    if let first = first_unseen(d) {
        d.messages.len() - d.messages.filter(m -> made_before(m, first)).len()
    } else { 0 }
}

/// How many of `c`'s messages the person looking has not seen.
fn unread_of_channel(c: TextChannel) -> Int {
    if let first = first_unseen(c) {
        c.messages.len() - c.messages.filter(m -> made_before(m, first)).len()
    } else { 0 }
}

/// Conversations waiting for the reader, in sidebar order. The sidebar,
/// the Unread page and embedded cards all count the same conversations.
fn unread_conversations(all: Conversations, me: Actor) -> List<TextChannel | Direct> {
    all.channels.flat_map(
        x -> match x {
            c: Category => unread_in(c),
            ch: TextChannel => if not ch.archived and first_unseen(ch) != .none {
                [ch]
            } else { [] },
            v: VoiceChannel => [],
            d: Direct => if d.people.contains(me) and first_unseen(d) != .none { [d] } else { [] },
        },
    )
}

/// Appends a formatting snippet (such as a code block or quote) into the draft being written.
action insert_formatting(d: Draft, snippet: Text) (icon: .code, label: "Insert formatting") {
    let cur = d.body.markdown
    let next = if cur.trim() == "" { snippet } else { "{cur}\n{snippet}" }
    d.body = RichText(next)
}

/// What the person is half-way through writing in `t`, as its row in the sidebar says it: the
/// first line of their draft, and nothing for a conversation with no draft of theirs.
fn draft_line(writing: List<Draft>, t: TextChannel | Thread | Direct) -> Option<Text> {
    for d in writing {
        if d.conversation == t and not d.body.is_empty() {
            let line = d.body.excerpt
            return .some(std.say("Draft: {line}"))
        }
    }
    .none
}

/// What is working in a conversation: the agent's turn that one of its recent messages answers in,
/// while that turn runs or waits on the person. Scans only the tail so 100k-message chats stay O(1).
fn working_turn(said: List<Message>) -> Option<host.Invoked> {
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
                            return t
                        }
                    }
                }
            }
        }
    }
    .none
}

/// Whether an agent has recently answered in `said` (tail-bounded so 100k-message chats stay O(1)).
fn has_agent_turn(said: List<Message>) -> Bool {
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
                    return true
                }
            }
        }
    }
    false
}

/// What one of an agent's answers cost, in US dollars: what its turn's model calls cost, which
/// is what its line shows beside the model. Nothing for a message a person wrote.
fn answer_cost(m: Message) -> Float {
    if m.turn == "" { 0.0 } else if let t = invoked(m.turn) { t.cost } else { 0.0 }
}

/// What the agent's recent answers in a conversation have cost, in US dollars (tail-bounded for
/// 100k-message scalability).
fn answers_cost(said: List<Message>) -> Float {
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
                total = total + answer_cost(m)
            }
        }
    }
    total
}

/// Whether the agent's turn that wrote `m` ended, as it may: stopped, broken off or done. An
/// answer that is still being written, or a person's message, has nothing to continue.
fn answer_ended(m: Message) -> Bool {
    if m.turn == "" {
        false
    } else if let t = invoked(m.turn) {
        t.state == "ended" or t.state == "failed" or t.state == "cancelled"
    } else { false }
}

/// How someone is in a call, as the sidebar says it under their name: their microphone or
/// hearing off, their camera on, their screen shared. Talking shows as the ring on their face.
/// Nothing while they only listen.
fn call_state(m: host.CallMember) -> Text {
    let says = [
        if m.deafened { std.say("Deafened") } else if m.muted { std.say("Muted") } else { "" },
        if m.camera { std.say("Camera on") } else { "" },
        if m.screen { std.say("Sharing their screen") } else { "" },
    ]
    says.filter(x -> x != "").join(", ")
}

/// Whether a relayed message may be linked to `member`: no one, or a person of the workspace.
fn member_here(member: Option<Actor>, me: Actor) -> Bool {
    if let p = member {
        p.kind() == .person and in_workspace(p, me)
    } else { true }
}

/// Whether `x` was made before `y`.
fn made_before(x: host.Resource, y: host.Resource) -> Bool {
    if let made = created(x)?.at {
        if let later = created(y)?.at { made < later } else { true }
    } else { false }
}

/// Whether `d` is the draft `me` writes in: theirs, whether they made it or Chat made it for them
/// as the conversation opened. Only its author reads a draft, so Chat's own process writes the
/// one an opening makes for its person, and the draft is theirs though Chat made it.
fn writes_in(d: Draft, me: Actor) -> Bool {
    if let made = created(d) { made.owner == me } else { false }
}

/// Opening a channel makes the draft its person writes in, when they have none: a press away and
/// back finds what they typed, on every device of theirs, and nobody else reads it.
opened action open_channel(c: TextChannel) {
    let all = root Conversations
    if not all.drafts.any(d -> d.conversation == c and writes_in(d, invoker)) {
        all.drafts.insert(Draft(conversation: c, body: RichText("")))
    }
}

/// [`open_channel`] for a direct conversation.
opened action open_direct(c: Direct) {
    let all = root Conversations
    if not all.drafts.any(d -> d.conversation == c and writes_in(d, invoker)) {
        all.drafts.insert(Draft(conversation: c, body: RichText("")))
    }
}

/// [`open_channel`] for a thread.
opened action open_thread(t: Thread) {
    let all = root Conversations
    if not all.drafts.any(d -> d.conversation == t and writes_in(d, invoker)) {
        all.drafts.insert(Draft(conversation: t, body: RichText("")))
    }
}

/// Ensures the invoker has a draft for `t` when viewing a thread inline inside the channel drawer.
action prepare_thread_draft(all: Conversations, t: Thread) -> Draft {
    if let draft = draft_for(all, t, invoker) {
        draft
    } else {
        all.drafts.insert(Draft(conversation: t, body: RichText("")))
    }
}

/// A view can open the same private draft as Chat without navigating away.
action prepare_agent_draft(all: Conversations, agent_id: Text) {
    if let agent = workspace.agents.agents.find(x -> x.id == agent_id and x.sub != .none) {
        if let who = agent_member(agent) {
            let d = message_person(all, who)
            if draft_for(all, d, invoker) == .none {
                all.drafts.insert(Draft(conversation: d, body: RichText("")))
            }
        }
    }
}

/// Whether a send names nothing to say: the draft's words when it sends one, else the body given.
fn empty_writing(draft: Option<Draft>, body: RichText) -> Bool {
    if let writing = draft {
        writing.body.is_empty() and writing.files.is_empty()
    } else { body.is_empty() }
}

/// Posts a message in a channel, a thread or a direct conversation as the invoker, answering
/// another when `reply_to` names one. History and the catch-up say what a person did in its own
/// words, counting the messages a step of them holds. A message in a direct conversation is news
/// to the other people in it: each is told once, on every device of theirs, who wrote and what,
/// and choosing the notice opens the conversation.
///
/// A composer names the person's `draft`: what it holds is the message, and the draft is emptied in
/// the same change, so the press is one step to undo. What is sent without a draft is the `body`
/// given, as a program writing a message says it. A reply an agent's `turn` writes begins empty
/// and takes the model's words as it writes them.
agents action send(
    to: TextChannel | Thread | Direct,
    body: RichText = RichText(""),
    reply_to: Option<Message> = .none,
    attachments: List<File> = [],
    turn: Text = "",
    draft: Option<Draft> = .none,
) -> Message uses notify (
    icon: .send,
    label: "Send",
    did: "wrote a message",
    did_many: "wrote {count} messages",
) {
    require turn != "" or not attachments.is_empty() or not empty_writing(draft, body) "Type a message first"
    // An open conversation can outlive an agent's grant.
    require match to {
        d: Direct => d.people
            .filter(p -> p.kind() == .agent)
            .all(p -> in_workspace(p, invoker.principal())),
        c: TextChannel => true,
        t: Thread => true,
    } "This agent is not in this workspace"
    let words = if let writing = draft { writing.body } else { body }
    // What the person chose for the message waits on their draft; what a program sends with it
    // comes as an argument.
    let carried = if let writing = draft {
        if attachments == writing.files {
            attachments
        } else {
            [attachments, writing.files].flat_map(x -> x)
        }
    } else { attachments }
    let m = Message(body: words, reply_to: reply_to, turn: turn)
    let sent = match to {
        c: TextChannel => c.messages.insert(m),
        // A reply in a thread set aside picks its talk up again.
        t: Thread => {
            t.archived = false
            if t.messages.is_empty() and t.name == std.say("New chat") {
                let title = auto_thread_title(t, invoker.principal(), words.text)
                if title != "" {
                    t.name = title
                }
            }
            t.messages.insert(m)
        }
        d: Direct => {
            let sent = d.messages.insert(m)
            // An agent reserves a reply before it has words. A blank notification
            // would interrupt the person for an answer they cannot read yet.
            if turn == "" or not words.is_empty() or not carried.is_empty() {
                let from = invoker.principal()
                for p in d.people.filter(p -> p != from and p.kind() == .person) {
                    notify(
                        to: p,
                        title: from.name() ?? phrase("tilolang-unnamed-member"),
                        body: words.text,
                        opens: d,
                    )
                }
            }
            sent
        }
    }
    // The files go onto the message once it stands: a collection belongs to a resource, and a
    // message under construction is none yet.
    for f in carried {
        sent.attachments.insert(
            Attached(name: f.name, media: f.media, size: f.size(), blob: f.url()),
        )
    }
    if let d = draft {
        clear_line(d)
        if not d.files.is_empty() { clear_attachments(d) }
    }
    sent
}

/// Adds the files a person chose to the message they are writing: the system's chooser runs this
/// with what was chosen, and the draft holds them until it is sent. The chooser offers every kind
/// of file, since a message carries any.
action attach(d: Draft, files: List<File>) (
    icon: .paperclip,
    label: "Attach files",
    did: "attached files",
) {
    d.files = [d.files, files].flat_map(x -> x)
}

/// Ensures the invoker has a private draft for `to` and attaches `files` to it, so any view over
/// a conversation (such as Assistant) can attach files without duplicating draft creation.
action attach_to(all: Conversations, to: TextChannel | Thread | Direct, files: List<File>) (
    icon: .paperclip,
    label: "Attach files",
    did: "attached files",
) {
    let d = all.drafts.find(x -> x.conversation == to and writes_in(x, invoker))
        ?? all.drafts.insert(Draft(conversation: to, body: RichText("")))
    d.files = [d.files, files].flat_map(x -> x)
}

/// Ensures a direct conversation with `who` and attaches `files` to the invoker's draft there.
action attach_to_person(all: Conversations, who: Actor, files: List<File>) (
    icon: .paperclip,
    label: "Attach files",
    did: "attached files",
) {
    let conv = message_person(all, who)
    attach_to(all, conv, files)
}

action clear_attachments(d: Draft) (icon: .x, label: "Remove attachments") {
    d.files = []
}

/// Takes a file off the message a person is writing, before it is sent.
action detach(d: Draft, file: File) (icon: .x, label: "Remove the file") {
    d.files = d.files.filter(f -> f.url() != file.url())
}

/// `me`'s private draft for `to`, when one exists.
fn draft_for(all: Conversations, to: TextChannel | Thread | Direct, me: Actor) -> Option<Draft> {
    all.drafts.find(x -> x.conversation == to and writes_in(x, me))
}

/// Posts `body` to `to` along with any files queued on the invoker's private draft for `to`,
/// clearing those queued files in the same change so one send is one undoable step.
action send_with_files(
    all: Conversations,
    to: TextChannel | Thread | Direct,
    body: RichText,
    reply_to: Option<Message> = .none,
) -> Message uses notify (icon: .send, label: "Send", did: "wrote a message") {
    let draft = draft_for(all, to, invoker)
    let carried = if let writing = draft { writing.files } else { [] }
    let sent = send(to, body, reply_to: reply_to, attachments: carried)
    if let writing = draft {
        if not writing.files.is_empty() { clear_attachments(writing) }
    }
    sent
}

/// Opens the file a message carries in the app that opens its kind: the file reaches that app as
/// the same content both read, never as a path neither has.
action open_attachment(f: Attached) uses files (icon: .external_link, label: "Open attachment") {
    match File.open(File.at(f.name, f.blob)) {
        .ok => {}
        .err(_) => {}
    }
}

/// Hands a message's attachment to the system's one Export…, which saves the copy where the
/// person says: the file is the one the message carries, at the name it came in as.
action save_attachment(f: Attached) -> File (
    icon: .download,
    label: "Save the attachment",
    export: "File",
) {
    File.at(f.name, f.blob)
}

/// The content address an attachment's bytes read at: the hash after `tilo-blob://`.
fn attached_hash(f: Attached) -> Text {
    if let at = f.blob.find("://") { f.blob.slice(at + 3, f.blob.len()) } else { f.blob }
}

/// What the workspace's host stopped keeping of `f`, when it stopped keeping it: a limit said so,
/// and every device reads the host's refusals as the workspace's content. The bytes stay where
/// they were posted, so the file still opens from whoever keeps it.
fn refusal_of(f: Attached) -> Option<workspace.Refusal> {
    workspace.content.refusals.find(r -> r.hash == attached_hash(f))
}

/// Writes `body` to `who`, a person or an agent, in the one direct conversation with them: the
/// one already open, else a new one in the sidebar. The message is sent as every message is.
action write_to(
    all: Conversations,
    who: Actor,
    body: RichText,
    reply_to: Option<Message> = .none,
    attachments: List<File> = [],
) -> Message uses notify (icon: .send, label: "Write to") {
    let d = message_person(all, who)
    let draft = draft_for(all, d, invoker)
    let carried = if let writing = draft {
        [attachments, writing.files].flat_map(x -> x)
    } else { attachments }
    let sent = send(d, body, reply_to: reply_to, attachments: carried)
    if let writing = draft {
        if not writing.files.is_empty() { clear_attachments(writing) }
    }
    sent
}

/// Writes down what has been said in a conversation so far, replacing what was written before:
/// what an agent's next turn there reads in place of the messages it covers.
action summarize(to: TextChannel | Thread | Direct, summary: Text) (
    icon: .file_text,
    label: "Summarize",
) {
    match to {
        c: TextChannel => {
            c.summary = summary
        }
        t: Thread => {
            t.summary = summary
        }
        d: Direct => {
            d.summary = summary
        }
    }
}

/// Sends a view as a message: its title as what the message says, its definition for anyone
/// who reads it to add to their own views. Optionally links `reply_to` and `turn` so agent-authored
/// views attach to the turn that created them for Undo and live rewriting.
action send_view(
    to: TextChannel | Thread | Direct,
    title: Text,
    definition: Text,
    reply_to: Option<Message> = .none,
    turn: Text = "",
) -> Message (icon: .eye, label: "Send a view", did: "shared a view") {
    require definition != "" "The view is empty"
    let m = Message(body: RichText(title), reply_to: reply_to, turn: turn, sent_view: definition)
    match to {
        c: TextChannel => c.messages.insert(m),
        t: Thread => {
            t.archived = false
            t.messages.insert(m)
        }
        d: Direct => d.messages.insert(m),
    }
}

/// Writes a view again: replaces the view a message of yours carries with a new writing of it,
/// so the same message shows the new view to everyone who reads it, and the form before stays
/// with the message's history. Only the message's author writes its view again.
action rewrite_view(m: Message, title: Text = m.body.excerpt, definition: Text) (
    icon: .eye,
    label: "Write the view again",
    did: "wrote a view again",
) {
    require created(m)?.owner == invoker "Only whoever sent a view writes it again"
    require m.sent_view != "" "The message carries no view"
    require definition != "" "The view is empty"
    m.body = RichText(title)
    m.sent_view = definition
}

/// Extracts the saved `WrittenView` resource address from `views#add`'s JSON output.
fn extract_saved_view(value: json.Value) -> Text {
    match value {
        .string(text) => text.trim(),
        .object(fields) => {
            if let hit = fields.get("resource") {
                let found = extract_saved_view(hit)
                if found != "" {
                    return found
                }
            }
            if let hit = fields.get("id") {
                let found = extract_saved_view(hit)
                if found != "" {
                    return found
                }
            }
            if let hit = fields.get("resources") {
                let found = extract_saved_view(hit)
                if found != "" {
                    return found
                }
            }
            if let hit = fields.get("value") {
                return extract_saved_view(hit)
            }
            ""
        }
        .array(items) => if let first = items.first() { extract_saved_view(first) } else { "" },
        .number(_) => "",
        .bool(_) => "",
        .null => "",
    }
}

/// Normalizes a saved `WrittenView` id to its published `tl:so.tilo.lang.views:<id>` address.
fn saved_view_address(raw: Text) -> Text {
    let trimmed = raw.trim()
    if trimmed == "" {
        ""
    } else if trimmed.starts_with("tl:") { trimmed } else { "tl:so.tilo.lang.views:{trimmed}" }
}

/// Saves the view carried by `m` into the invoker's own Views through Views' `add` action, keeping
/// the message's original author as the view's code author. When `existing` is non-empty, reuses
/// it without creating a duplicate. Returns the saved view's resource address on success, or
/// `"err:<reason>"` when refused or failed.
action save_view(m: Message, existing: Text = "") -> Text (
    icon: .bookmark,
    label: "Save to Views",
    did: "saved a view",
) {
    require m.sent_view != "" "The message carries no view"
    if existing.trim() != "" {
        return existing.trim()
    }
    let id_json = json.encode(m.id())
    let label_json = json.encode(m.body.excerpt)
    let payload = "\{\"m\":\{\"app\":\"so.tilo.chat\",\"kind\":\"tl.so.tilo.chat.Message\",\"id\":{id_json},\"label\":{label_json}\}\}"
    match json.parse(payload) {
        .ok(arguments) => {
            let answer = actions.call(address: "so.tilo.lang.views/views#add", arguments: arguments)
            if answer.status == .ended {
                let from_output = if let out = answer.output {
                    saved_view_address(extract_saved_view(out))
                } else { "" }
                if from_output != "" {
                    from_output
                } else if let rec = answer.records.first() {
                    saved_view_address(rec.record)
                } else { "err:Couldn't save view" }
            } else {
                let reason = if let why = answer.failure { why } else { "Couldn't save view" }
                "err:{reason}"
            }
        }
        .err(_) => "err:Couldn't save view",
    }
}

/// Opens a specific saved view resource in its own window, optionally beside the current window.
/// Returns `""` on success, or an error message if opening was refused.
action open_saved_view(resource: Text, beside: Bool = false) -> Text (
    icon: .external_link,
    label: "Open view",
) {
    require resource.trim() != "" "Save the view first"
    let res_json = json.encode(resource.trim())
    let payload = if beside {
        "\{\"resource\":{res_json},\"beside\":\"right\"\}"
    } else { "\{\"resource\":{res_json}\}" }
    match json.parse(payload) {
        .ok(arguments) => {
            let answer = actions.call(address: "so.tilo.session/shell#open", arguments: arguments)
            if answer.status == .ended {
                ""
            } else if let why = answer.failure { why } else { "Couldn't open view" }
        }
        .err(_) => "Couldn't open view",
    }
}

/// Ensures `m`'s view is saved once (reusing `existing` when present) and opens that specific
/// saved view resource. Returns `"err:<reason>"` without navigating if saving fails,
/// `"open_err:<saved>|<reason>"` if saving succeeded but opening failed, or `<saved>` on success.
action save_and_open_view(m: Message, existing: Text = "", beside: Bool = false) -> Text (
    icon: .external_link,
    label: "Open view",
) {
    let saved = save_view(m, existing: existing)
    if saved.starts_with("err:") {
        return saved
    }
    let open_err = open_saved_view(saved, beside: beside)
    if open_err != "" {
        return "open_err:{saved}|{open_err}"
    }
    saved
}

fn view_result_id(res: Text) -> Text {
    if res.starts_with("err:") {
        ""
    } else if res.starts_with("open_err:") {
        res.slice(9, res.len()).split("|").first() ?? ""
    } else { res }
}

fn view_result_error(res: Text) -> Text {
    if res.starts_with("err:") {
        res.slice(4, res.len())
    } else if res.starts_with("open_err:") {
        let rest = res.slice(9, res.len())
        if let bar = rest.find("|") { rest.slice(bar + 1, rest.len()) } else { rest }
    } else { "" }
}

/// Shares one of the person's windows live into a conversation: the shell shares the window with
/// the workspace, as its own window bar does, and the message refers to that share, so the
/// conversation shows the window live where the message stands. Its sharer chooses whether the
/// members viewing it may control it.
action share_window(
    to: TextChannel | Thread | Direct,
    window: Text (label: "Window"),
    can_edit: Bool = false,
) -> Message (icon: .screen_share, label: "Share a window", did: "shared a window") {
    require device.windows.all.any(w -> w.key == window and not w.elsewhere) "Only a window open on this device can be shared from here"
    let share = if let w = device.windows.all.find(w -> w.key == window) {
        LiveShare(
            window: window,
            workspace: w.workspace_key,
            title: w.title,
            app_name: w.origin_app,
            icon: w.icon,
            can_edit: can_edit,
        )
    } else {
        LiveShare(window: window, can_edit: can_edit)
    }
    if not device.shares.sharing.any(x -> x.tab == window) {
        device.share(device.shares, tab: window)
    }
    device.allow_remote_input(device.shares, tab: window, on: can_edit)
    let m = Message(body: RichText(share.title), live_share: .some(share))
    match to {
        c: TextChannel => c.messages.insert(m),
        t: Thread => t.messages.insert(m),
        d: Direct => d.messages.insert(m),
    }
}

/// Lets the members viewing a window shared into a conversation control it, or only view it: the
/// shell's share changes, and the message says so.
action set_share_access(m: Message, can_edit: Bool) (
    icon: .mouse_pointer_2,
    label: "Change what others may do",
) {
    require created(m)?.owner == invoker "Only whoever shared the window can change what others may do there"
    require still_shared(m) "The window is no longer shared"
    if let s = m.live_share {
        device.allow_remote_input(device.shares, tab: s.window, on: can_edit)
        m.live_share = .some(shared_as(s, can_edit: can_edit, ended: false))
    }
}

/// Stops sharing a window shared into a conversation: the shell's share ends, and the message
/// says the window is no longer shared in its place.
action stop_sharing(m: Message) (
    icon: .eye_off,
    label: "Stop sharing",
    did: "stopped sharing a window",
) {
    require created(m)?.owner == invoker "Only whoever shared the window can stop sharing it"
    require still_shared(m) "The window is no longer shared"
    if let s = m.live_share {
        device.stop(device.shares, tab: s.window)
        m.live_share = .some(shared_as(s, can_edit: s.can_edit, ended: true))
    }
}

/// Whether `m` shares a window its sharer has not stopped sharing.
fn still_shared(m: Message) -> Bool {
    if let s = m.live_share { not s.ended } else { false }
}

/// `s` as it stands after a change of what others may do there, or its end.
fn shared_as(s: LiveShare, can_edit: Bool, ended: Bool) -> LiveShare {
    LiveShare(
        window: s.window,
        workspace: s.workspace,
        title: s.title,
        app_name: s.app_name,
        icon: s.icon,
        can_edit: can_edit,
        ended: ended,
    )
}

/// Posts a message written on another service, as it was written there: who wrote it, as that
/// service names them, where and when. A bridge relays another service's conversation this
/// way; the message's history names the bridge, and the message says whom it relays.
action relay(
    to: TextChannel | Thread | Direct,
    body: RichText,
    by: Text,
    written_in: Text,
    written: Int = 0,
    attachments: List<File> = [],
    reply_to: Option<Message> = .none,
    avatar: Text = "",
    service: Text = "",
    outside_emoji: List<OutsideEmoji> = [],
    member: Option<Actor> = .none,
) -> Message (icon: .send, label: "Relay", did: "relayed a message") {
    require by.trim() != "" "Say who wrote the message"
    require member_here(member, invoker) "The person a relayed message is linked to is not in this workspace"
    let m = Message(
        body: body,
        reply_to: reply_to,
        by: by.trim(),
        written_in: written_in,
        written: written,
        outside: .some(
            OutsideAuthor(
                name: by.trim(),
                avatar: avatar,
                service: if service == "" { written_in } else { service },
                member: member,
            ),
        ),
    )
    let sent = match to {
        c: TextChannel => c.messages.insert(m),
        t: Thread => t.messages.insert(m),
        d: Direct => d.messages.insert(m),
    }
    // The files go onto the message once it stands: a collection belongs to a resource, and a
    // message under construction is none yet.
    for f in attachments {
        sent.attachments.insert(
            Attached(name: f.name, media: f.media, size: f.size(), blob: f.url()),
        )
    }
    for e in outside_emoji {
        sent.outside_emoji.insert(e)
    }
    sent
}

/// Relays a reaction someone gave a message where it was written, as that place names them: the
/// counterpart of `relay` for a reaction. A bridge carrying another service's conversation here
/// makes these, so a reaction made there shows under the person's name rather than the bridge's;
/// `given` false takes it back. The reaction's history names the bridge, and the message says
/// whom it relays.
action relay_reaction(m: Message, emoji: Text, persona: Text, by: Text, given: Bool = true) (
    icon: .smile_plus,
    label: "Relay a reaction",
    did: "relayed a reaction",
) {
    require emoji.trim() != "" "Say which emoji"
    require persona.trim() != "" "Say who gave the reaction"
    require by.trim() != "" "Say what they are called there"
    let held = m.relayed_reactions.filter(
        r -> r.emoji == emoji.trim() and r.persona == persona.trim(),
    )
    if given {
        if held.is_empty() {
            m.relayed_reactions.insert(
                RelayedReaction(emoji: emoji.trim(), persona: persona.trim(), by: by.trim()),
                key: "reaction:{emoji.trim()}/{persona.trim()}",
            )
        } else {
            // The name that place shows may have changed since: it says the current one.
            for r in held {
                r.by = by.trim()
            }
        }
    } else {
        for r in held {
            m.relayed_reactions.remove(r)
        }
    }
}

/// Deletes a channel and what was said in it, from the sidebar or the category it is in.
destructive action delete_channel(from: Conversations | Category, ch: TextChannel | VoiceChannel) (
    did: "deleted a channel",
    icon: .trash,
    label: "Delete channel",
) {
    require moderates(invoker) "Only the workspace's moderators delete a channel"
    match from {
        all: Conversations => {
            all.channels.remove(ch)
            for item in all.channels {
                match item {
                    cat: Category => cat.channels.remove(ch),
                    t: TextChannel => {}
                    v: VoiceChannel => {}
                    d: Direct => {}
                }
            }
        }
        c: Category => c.channels.remove(ch),
    }
}

/// Deletes a category that holds no channel.
destructive action delete_category(all: Conversations, c: Category) (
    did: "deleted a category",
    icon: .trash,
    label: "Delete category",
) {
    require moderates(invoker) "Only the workspace's moderators delete a category"
    require c.channels.is_empty() "Move or delete its channels first"
    all.channels.remove(c)
}

/// Moves a channel to a place in the sidebar: under `category`, or outside any, at `at` among
/// the channels listed there (the end when it is negative). A move keeps the channel and what
/// was written in it.
action move_channel(
    all: Conversations,
    ch: TextChannel | VoiceChannel,
    category: Option<Category> = .none,
    at: Int = -1,
) (icon: .arrow_up_down, label: "Move channel") {
    if let c = category {
        let place = if at < 0 { c.channels.len() } else { at }
        c.channels.move(ch, to: place)
    } else {
        let place = if at < 0 { all.channels.len() } else { at }
        all.channels.move(ch, to: place)
    }
}

/// Moves a category to a place in the sidebar, at `at` among the categories and channels listed
/// there (the end when it is negative). Its own channels move with it.
action move_category(all: Conversations, c: Category, at: Int = -1) (
    icon: .arrow_up_down,
    label: "Move category",
) {
    let place = if at < 0 { all.channels.len() } else { at }
    all.channels.move(c, to: place)
}

/// Renames a text channel. What was said in it stays.
action rename_channel(ch: TextChannel, name: Text) (
    icon: .pencil,
    label: "Rename channel",
    did: "renamed a channel",
) {
    require moderates(invoker) "Only the workspace's moderators rename a channel"
    require name.trim() != "" "Name the channel first"
    ch.name = name.trim()
}

/// Renames a voice channel. A call in it is untouched.
action rename_voice_channel(ch: VoiceChannel, name: Text) (
    icon: .pencil,
    label: "Rename voice channel",
    did: "renamed a voice channel",
) {
    require moderates(invoker) "Only the workspace's moderators rename a channel"
    require name.trim() != "" "Name the channel first"
    ch.name = name.trim()
}

/// Says what a channel is for, in its topic.
action set_topic(ch: TextChannel, topic: Text) (
    icon: .file_text,
    label: "Set the topic",
    did: "set a channel's topic",
) {
    require moderates(invoker) "Only the workspace's moderators set a channel's topic"
    ch.topic = topic.trim()
}

/// Renames a category. Its channels stay in it.
action rename_category(c: Category, name: Text) (
    icon: .pencil,
    label: "Rename category",
    did: "renamed a category",
) {
    require moderates(invoker) "Only the workspace's moderators rename a category"
    require name.trim() != "" "Name the category first"
    c.name = name.trim()
}

/// Sets a channel aside, out of the sidebar, keeping everything said in it, or brings it back.
action archive_channel(ch: TextChannel, archived: Bool = not ch.archived) (
    icon: .archive,
    label: if archived { "Archive channel" } else { "Restore channel" },
    did: if archived { "archived a channel" } else { "restored a channel" },
) {
    require moderates(invoker) "Only the workspace's moderators archive a channel"
    ch.archived = archived
}

/// Whether the person acting made `t`.
fn mine(t: Thread) -> Bool {
    created(t)?.mine ?? false
}

/// Renames a thread. Its starter or a moderator may.
action rename_thread(t: Thread, name: Text) (
    icon: .pencil,
    label: "Rename thread",
    did: "renamed a thread",
) {
    require moderates(invoker) or mine(t) "Only who started it or a moderator renames a thread"
    require name.trim() != "" "Name the thread first"
    t.name = name.trim()
}

/// Sets a thread aside once its talk is done, keeping everything said in it, or reopens it. Its
/// chip says so under the message it started from; a reply in it reopens it. The person who
/// started it or a moderator does this.
action archive_thread(t: Thread, archived: Bool = not t.archived) (
    icon: .archive,
    label: if archived { "Archive thread" } else { "Reopen thread" },
    did: if archived { "archived a thread" } else { "reopened a thread" },
) {
    require moderates(invoker) or mine(t) "Only who started it or a moderator archives a thread"
    t.archived = archived
}

/// Permanently deletes a thread from its channel or direct conversation. Its starter or a
/// moderator may.
destructive action delete_thread(from: TextChannel | Direct, t: Thread) (
    icon: .trash_2,
    label: "Delete thread",
    did: "deleted a thread",
) {
    require moderates(invoker) or mine(t) "Only who started it or a moderator deletes a thread"
    match from {
        c: TextChannel => c.threads.remove(t),
        d: Direct => d.threads.remove(t),
    }
}

/// Forks a conversation into a new thread in `from`, copying messages up to and including `up_to`
/// (or the entire conversation when `up_to` is omitted) so a person can branch off cleanly.
action fork_thread(
    from: Direct,
    source: Direct | Thread,
    up_to: Option<Message> = .none,
    name: Text = "",
) -> Thread (icon: .git_branch, label: "Fork chat", did: "forked a chat") {
    let source_msgs: List<Message> = match source {
        d: Direct => d.messages,
        t: Thread => t.messages,
    }
    let carried: List<Message> = if let stop_m = up_to {
        if let idx = source_msgs.index_of(stop_m) { source_msgs.take(idx + 1) } else { source_msgs }
    } else { source_msgs }
    let base_name = match source {
        d: Direct => std.say("Forked chat"),
        t: Thread => std.say("{t.name} (Fork)"),
    }
    let title = if name.trim() != "" { name.trim() } else { base_name }
    let forked = from.threads.insert(Thread(name: title))
    for m in carried {
        let who_name = if let made = created(m) { made.who.name() ?? m.by } else { m.by }
        let copied = forked.messages.insert(
            Message(
                body: m.body,
                turn: m.turn,
                reasoning: m.reasoning,
                sent_view: m.sent_view,
                by: who_name,
            ),
        )
        for att in m.attachments {
            copied.attachments.insert(
                Attached(name: att.name, media: att.media, size: att.size, blob: att.blob),
            )
        }
    }
    forked
}

/// Changes what a message says. Only its author may. An agent retrying its answer writes it
/// again in the same message, naming the new turn.
action edit(
    m: Message,
    body: RichText = m.body,
    turn: Text = m.turn,
    reasoning: Text = m.reasoning,
) (icon: .pencil, label: "Edit", did: "edited a message") {
    require created(m)?.owner == invoker "Only its author can edit a message"
    // An agent's answer is written as it comes, and its model may reason before it writes a
    // word: its message stands empty until then.
    require turn != "" or not body.is_empty() "Type a message first"
    m.body = body
    m.turn = turn
    m.reasoning = reasoning
}

/// Asks the agent that wrote `m` to carry on where its answer stopped: a reply to it from the
/// person, naming the agent, which the agent's next turn reads with the answer before it. An answer that ran out
/// of room, was stopped or broke off is finished this way, not written again from its start.
action continue_answer(to: TextChannel | Thread | Direct, m: Message) -> Message (
    icon: .skip_forward,
    label: "Continue",
    did: "asked an answer to continue",
) {
    require m.turn != "" "Only an agent's answer continues"
    let words = std.say(
        "Continue your answer where it stopped, without repeating it or doing anything again.",
    )
    // The reply names the agent, as a person's own "@" does: that is what starts its turn in a
    // channel, where a reply alone would not.
    let asked = Message(
        body: if let agent = created(m)?.who {
            RichText(agent, " ", words)
        } else { RichText(words) },
        reply_to: .some(m),
    )
    match to {
        c: TextChannel => c.messages.insert(asked),
        t: Thread => t.messages.insert(asked),
        d: Direct => d.messages.insert(asked),
    }
}

/// Deletes a message from the channel or thread it is in. Its author, or anyone the
/// channel's permissions allow, may: the platform undoes it rather than asking first, and the
/// removal is a version of the message, so who removed it stays answerable. Its reports stay,
/// saying it was deleted, as far as the one deleting reads them.
destructive action delete(to: TextChannel | Thread | Direct, m: Message) (
    icon: .trash,
    label: "Delete",
    did: "deleted a message",
) {
    match to {
        c: TextChannel => {
            for r in c.reports.filter(r -> r.message == m) {
                r.message = .none
            }
            c.messages.remove(m)
        }
        t: Thread => {
            for r in t.reports.filter(r -> r.message == m) {
                r.message = .none
            }
            t.messages.remove(m)
        }
        d: Direct => {
            for r in d.reports.filter(r -> r.message == m) {
                r.message = .none
            }
            d.messages.remove(m)
        }
    }
}

/// Pins a message to its channel, or unpins it.
action pin(m: Message, pinned: Bool = not m.pinned) (
    label: if pinned { "Pin" } else { "Unpin" },
    icon: .pin,
    on: m.pinned,
    did: if pinned { "pinned a message" } else { "unpinned a message" },
) {
    m.pinned = pinned
}

/// Adds your reaction with an emoji to a message, or takes it back when you had reacted with it.
action react(m: Message, emoji: Text) (
    icon: .smile_plus,
    label: "React",
    did: "reacted to a message",
) {
    let mine = if let who = m.reactions.get(emoji) { who.any(p -> p == invoker) } else { false }
    if mine { m.reactions.remove(emoji, invoker) } else { m.reactions.add(emoji, invoker) }
}

/// Reports a message of a conversation to the workspace's moderators, saying why when the
/// reporter does. Who reported it is the report's history's, so moderators see who asked; the
/// conversation keeps it, with who wrote the message and what it said, after the message is
/// deleted.
action report(to: TextChannel | Thread | Direct, m: Message, reason: Text = "") -> Report (
    icon: .flag,
    label: "Report",
    did: "reported a message",
) {
    let filed = Report(
        message: m,
        person: created(m)?.who,
        said: m.body.excerpt,
        reason: reason.trim(),
    )
    match to {
        c: TextChannel => c.reports.insert(filed),
        t: Thread => t.reports.insert(filed),
        d: Direct => d.reports.insert(filed),
    }
}

/// Copies what a message says, as plain words, to the clipboard.
action copy_text(m: Message) uses clipboard (icon: .copy, label: "Copy text") {
    clipboard.copy(m.body.text)
}

/// Copies a generated view's tilolang source code to the clipboard.
action copy_view_source(m: Message) uses clipboard (icon: .copy, label: "Copy source") {
    clipboard.copy(m.sent_view)
}

/// A conversation as a Markdown file, which the system's one Export… lists and saves where the
/// person says: every message in order, each under the name it shows with and the time it was
/// written.
action export_markdown(conversation: TextChannel | Thread | Direct) -> File (
    icon: .download,
    export: "Markdown",
) {
    File.of_text("{conversation_name(conversation)}.md", transcript(conversation))
}

/// How a conversation reads as Markdown: every message in order, each under the name it shows
/// with and the time it was written.
fn transcript(conversation: TextChannel | Thread | Direct) -> Text {
    match conversation {
        ch: TextChannel => std.transcript_markdown("#{ch.name}", ch.messages.map(m -> entry(m))),
        t: Thread => std.transcript_markdown(t.name, t.messages.map(m -> entry(m))),
        d: Direct => std.transcript_markdown(d.name, d.messages.map(m -> entry(m))),
    }
}

/// What a conversation's exported file is called: its name, or the people a direct
/// conversation's id names when it has none.
fn conversation_name(conversation: TextChannel | Thread | Direct) -> Text {
    let name = match conversation {
        ch: TextChannel => ch.name,
        t: Thread => t.name,
        d: Direct => d.name,
    }
    let trimmed = name.trim()
    if trimmed == "" { "conversation" } else { trimmed }
}

/// One message as an exported conversation says it.
fn entry(m: Message) -> Text {
    std.transcript_entry(shown_name(m), created(m)?.at, m.body.markdown)
}

/// The name a message shows under: the account it was written by elsewhere, else the persona it
/// carries, else whoever wrote it here.
fn shown_name(m: Message) -> Text {
    if let o = m.outside {
        return o.name
    }
    if m.by != "" {
        return m.by
    }
    if let made = created(m) {
        return made.who.name() ?? phrase("tilolang-unnamed-member")
    }
    ""
}

/// Reports a person to the workspace's moderators, for how they behave here rather than for one
/// message: what the reporter says is the whole of it, and the moderators decide it as any other
/// report.
action report_person(all: Conversations, who: Actor, reason: Text) -> Report (
    icon: .flag,
    label: "Report person",
    did: "reported a person",
) {
    require who != invoker "You can't report yourself"
    require reason.trim() != "" "Say what happened"
    all.reports.insert(Report(message: .none, person: who, said: "", reason: reason.trim()))
}

/// Settles a report: what a moderator decided about it. A report whose decision was overturned
/// is decided again this way.
action decide(r: Report, decision: Text) (icon: .shield, label: "Decide", did: "decided a report") {
    require moderates(invoker) "Only the workspace's moderators settle a report"
    require decision.trim() != "" "Say what was decided"
    r.decision = decision.trim()
    r.overturned = ""
}

/// Overturns what was decided about a report, saying why: the report is open again, for a
/// moderator to decide anew, and the decision overturned stays in its history. A ban it decided
/// is lifted, so the person may come back.
action overturn(r: Report, why: Text) (
    icon: .undo_2,
    label: "Overturn decision",
    did: "overturned a decision",
) {
    require moderates(invoker) "Only the workspace's moderators overturn a decision"
    require r.decision != "" "Only a decided report can be overturned"
    require why.trim() != "" "Say why the decision is overturned"
    if r.banned {
        if let who = r.person {
            workspace.unban(workspace.members, person: who)
        }
        r.banned = false
    }
    r.overturned = why.trim()
}

/// Bans a person from the workspace: they leave it and stay out until a moderator lifts the ban.
/// The workspace's own ban decides who may, its owners and moderators; Chat keeps the ban on the
/// moderators' Reports page as a decided report, which overturning lifts.
action ban(all: Conversations, who: Actor, reason: Text) -> Report (
    icon: .ban,
    label: "Ban",
    did: "banned a person",
) {
    require who != invoker "You can't ban yourself"
    require reason.trim() != "" "Say why"
    workspace.ban(workspace.members, person: who)
    all.reports.insert(
        Report(
            message: .none,
            person: who,
            said: "",
            reason: reason.trim(),
            decision: "Banned",
            banned: true,
        ),
    )
}

/// Settles a report by banning the person it is about from the workspace, as [`ban`] does.
action ban_reported(r: Report) (icon: .ban, label: "Ban", did: "banned a person") {
    require r.banned == false "They are banned already"
    require r.person != .none "The report names nobody to ban"
    require r.person != .some(invoker) "You can't ban yourself"
    if let who = r.person {
        workspace.ban(workspace.members, person: who)
    }
    r.decision = "Banned"
    r.overturned = ""
    r.banned = true
}

/// Whether a report waits on a moderator: nothing decided yet, or its decision overturned.
fn report_open(r: Report) -> Bool {
    r.decision == "" or r.overturned != ""
}

/// Whether `who` acts on what other people wrote here, as the workspace's moderators and its
/// owner do: the roles the workspace gave them, never something Chat keeps.
fn moderates(who: Actor) -> Bool {
    let role = who.role() ?? ""
    role == "moderator" or role == "owner"
}

/// Starts a thread from a message of a channel or a direct conversation, named after what the
/// message says.
action start_thread(c: TextChannel | Direct, m: Message, name: Text = m.body.excerpt) -> Thread (
    icon: .message_square,
    label: "Start thread",
) {
    let made = match c {
        ch: TextChannel => {
            let t = ch.threads.insert(Thread(name: name))
            m.thread = t
            t
        }
        d: Direct => {
            let t = d.threads.insert(Thread(name: name))
            m.thread = t
            t
        }
    }
    made
}

/// Chat's Unread place, as another app's page shows it: the conversations with something the
/// person looking has not read, in the sidebar's order — the channels outside a category, then
/// each category's own — each drawn by its type's row view. What a conversation holds unseen is
/// its messages, the items of its own list, so the place is the ones a transcript would stand
/// its "New messages" line in (`first_unseen`, as the channel and direct views read it);
/// `unseen` of the conversation itself is the changes to it, which saying where people talk is
/// not. A message that names them is one of those messages, so a mention counts here as any
/// unread message does. A category says nothing itself, so it never stands here; its channels
/// stand where they are.
view unread(all: Conversations) {
    let needing = unread_conversations(all, invoker)
    ui.NavShell(content_kind: .page, title: "Unread") {
        content: {
            if needing.is_empty() {
                ui.EmptyState(
                    "All caught up",
                    icon: .inbox,
                    message: "No unread messages across your channels or direct messages.",
                )
            } else {
                ui.Scroll(fill_height: true) {
                    stack(gap: .related, padding: .section) {
                        for x in needing {
                            show(x, row: true)
                        }
                    }
                }
            }
        }
    }
}

/// The conversations `c` holds that the person looking has not read. A voice channel holds no
/// messages, so it never stands here.
fn unread_in(c: Category) -> List<TextChannel | Direct> {
    c.channels.flat_map(
        x -> match x {
            ch: TextChannel => if not ch.archived and first_unseen(ch) != .none {
                [ch]
            } else { [] },
            v: VoiceChannel => [],
        },
    )
}

/// The workspace's skills: how kinds of work are done here, each as a row that opens it, with
/// the entry that starts another at their foot.
view skills(all: Conversations) {
    state opened: Option<Skill> = .none
    on show(s: Skill): set(opened, s)
    ui.Docked {
        foot: {
            stack {
                std.add_entry("New skill", new_skill(all))
            }
        }
        if all.skills.is_empty() {
            ui.EmptyState(
                "No skills yet",
                icon: .sparkles,
                message: "Skills say how work is done in this workspace, and its agents read them.",
            )
        } else {
            std.list(all.skills, opened) { (s, at) ->
                ui.ListItem(item: s, presence: at) {
                    skill_row(s)
                }
            }
        }
    }
}

/// A skill: what it is called, the work it is for, how that work is done here and the form of
/// its result, each written in place.
view skill(s: Skill) {
    std.document(s) {
        ui.TextInput(bind: s.name, title: true, placeholder: "Enter skill name")
        stack(gap: .group) {
            stack(gap: .tight) {
                text("When it applies", role: .label)
                ui.TextInput(bind: s.work, placeholder: "Describe when to use this skill")
            }
            stack(gap: .tight) {
                text("How it is done here", role: .label)
                ui.TextInput(bind: s.how, lines: 6, placeholder: "Enter instructions")
            }
            stack(gap: .tight) {
                text("The form of the result", role: .label)
                ui.TextInput(bind: s.form, placeholder: "Output format (optional)")
            }
            stack(gap: .tight) {
                text("The model", role: .label)
                ui.TextInput(bind: s.model, placeholder: "provider/model (optional)")
            }
            if not s.examples.is_empty() {
                stack(gap: .tight) {
                    text("Examples", role: .label)
                    for e in s.examples {
                        example_row(s, e)
                    }
                }
            }
        }
        std.after_body {
            std.history(s)
        }
    }
}

/// An example a skill keeps: the result, whether the person accepted it, and what they said
/// about it, with the way to take it out.
view example_row(s: Skill, e: Example) {
    row(gap: .related, align: .start) {
        ui.Icon(
            if e.accepted { .circle_check } else { .x },
            size: .small,
            tone: if e.accepted { .success } else { .danger },
            description: if e.accepted {
                "Accepted: more like this"
            } else { "Rejected: less like this" },
        )
        stack(fill: 1.0, gap: .none) {
            text(e.text, role: .body)
            if e.note != "" {
                text(e.note, role: .caption, secondary: true)
            }
        }
        ui.Button("Remove", icon: .trash, role: .destructive) {
            on press: drop_example(s, e)
        }
    }
}

/// The workspace's own assistant among its agents, as the workspace's record of them keeps it:
/// the first one a person made that no MCP client connects as, by the order it was made. The
/// assistant is no app's agent: it works for the workspace, and its conversation is the one
/// under Direct messages. None where the workspace keeps none.
fn assistant(roster: workspace.WorkspaceAgent) -> Option<workspace.Agent> {
    roster.agents
        .filter(a -> a.sub == .none)
        .filter(a -> a.mcp_client == .none)
        .filter(a -> a.state == .active)
        .sort_by(a -> a.created_at)
        .first()
}

/// The sub-agents `main` started, in the order the record lists them: each with the job it was
/// started for, the role it was given and how it stands.
fn subs_of(roster: workspace.WorkspaceAgent, main: workspace.Agent) -> List<workspace.Agent> {
    roster.agents.filter(
        a -> match a.sub {
            .none => false,
            .some(sub) => sub.started_by == main.id,
        },
    )
}

/// How a sub-agent stands, in the person's words.
fn standing(sub: workspace.Sub) -> Text {
    if sub.stands == .working {
        "Working"
    } else if sub.stands == .needs_person {
        "Needs you"
    } else if sub.stands == .failed {
        "Failed"
    } else if sub.stands == .stopped { "Stopped" } else { "Done" }
}

/// What an agent has spent, in millionths of the currency, as a person reads it: two hundredths
/// when it spent any.
fn money(micros: Int) -> Text {
    let cents = micros / 10000
    let units = cents / 100
    let rest = cents - units * 100
    if rest == 0 { "{units}" } else if rest < 10 { "{units}.0{rest}" } else { "{units}.{rest}" }
}

/// What the assistant spent against its day's limit, in the person's words: the record's last
/// counted day, which a new day starts afresh.
fn spend_words(a: workspace.Agent) -> Text {
    let spent = match a.spent {
        .none => "0",
        .some(s) => money(s.cost_micros),
    }
    match a.spend_limit_micros {
        .none => "{spent} with no day limit",
        .some(limit) => "{spent} of {money(limit)} a day",
    }
}

/// The assistant: how it stands, the model it plans with, chosen in Settings, and what it
/// spent. The record of the workspace's agents is read here as the session publishes it; the
/// window keeps no copy, and the model is changed where the workspace chooses its models.
view supervision(all: Conversations) {
    let roster = workspace.agents
    match assistant(roster) {
        .none => no_assistant(all, roster),
        .some(a) => ui.NavShell(content_kind: .page, title: "Supervision", actions: []) {
            content: {
                ui.Scroll(fill_height: true) {
                    page {
                        stack(gap: .group) {
                            ui.ListRow(title: "{a.name} is on", icon: .bot)
                            stack(gap: .tight) {
                                text("Model", role: .label)
                                text(
                                    match a.model {
                                        .none => "Chosen in Settings",
                                        .some(model) => model,
                                    },
                                )
                                ui.Link(
                                    "settings://agent_models",
                                    label: "Change in Settings",
                                    role: .caption,
                                )
                            }
                            stack(gap: .tight) {
                                text("Spent", role: .label)
                                text(spend_words(a))
                            }
                        }
                    }
                }
            }
        },
    }
}

/// The sub-agents the assistant started: the job each was given, the role it works as and how
/// it stands. It reads the workspace's record of its agents; a sub-agent cannot read the main
/// chat, and its conversation is its own.
view sub_agents(all: Conversations) {
    state opened: Option<workspace.Agent> = .none
    let roster = workspace.agents
    match assistant(roster) {
        .none => no_assistant(all, roster),
        .some(a) => {
            let subs = subs_of(roster, a)
            let privacy = std.say(
                "Each sub-agent has a separate conversation under Direct messages and cannot read the main chat.",
            )
            ui.NavShell(content_kind: .page, title: "Sub-agents of {a.name}", actions: []) {
                actions: {
                    if not subs.is_empty() {
                        ui.Button("Start a sub-agent", icon: .plus, role: .primary, size: .small) {
                            on press: open(all, view: start_sub_agent)
                        }
                    }
                }
                content: {
                    if subs.is_empty() {
                        ui.EmptyState(
                            "No sub-agents",
                            icon: .users,
                            message: privacy,
                            action: "Start a sub-agent",
                        ) {
                            on act: open(all, view: start_sub_agent)
                        } as first_sub_agent
                    } else {
                        ui.Scroll(fill_height: true) {
                            page {
                                stack(gap: .group) {
                                    text(privacy, role: .caption, secondary: true)
                                    for s in subs {
                                        if let sub = s.sub {
                                            ui.Card(item: s, accessible_name: sub.job) {
                                                ui.ListRow(
                                                    title: sub.job,
                                                    secondary: sub.role,
                                                    value: standing(sub),
                                                    icon: .users,
                                                )
                                                if sub.line.trim() != "" and sub.line != sub.job {
                                                    ui.Text(
                                                        sub.line,
                                                        role: .caption,
                                                        secondary: true,
                                                        lines: 3,
                                                    )
                                                }
                                                on activate: set(opened, s)
                                            }
                                        }
                                    }
                                    if let one = opened {
                                        sub_agent(one)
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

/// One sub-agent: the job it was started for, the role it works as, how it stands, and where
/// its conversation is. It cannot read the main chat; what it says is its own conversation's,
/// under Direct messages.
view sub_agent(s: workspace.Agent) {
    if let sub = s.sub {
        stack(gap: .group) {
            ui.Text(sub.job, role: .title)
            if sub.role.trim() != "" {
                text(sub.role, role: .caption, secondary: true)
            }
            ui.ListRow(title: s.name, value: standing(sub), icon: .users)
            if sub.line.trim() != "" and sub.line != sub.job {
                ui.Text(sub.line, role: .body)
            }
            text(
                "It cannot read the main chat. Its conversation is its own, under Direct messages.",
                role: .caption,
                secondary: true,
            )
        }
    }
}

/// The member an agent stands in as: the agent member whose own id is the record's, whatever
/// name the workspace shows it by.
fn agent_member(agent: workspace.Agent) -> Option<Actor> {
    workspace.members.people.find(p -> p.kind() == .agent and p.agent() == agent.id)
}

/// Asks the assistant to start a sub-agent for `job`, in the direct conversation it answers in:
/// the record's own `start-sub-agent` is the assistant's to call there, and the sub-agent reports
/// in that conversation, where the person follows it. None where the workspace keeps no
/// conversation with the assistant yet.
action ask_for_sub_agent(
    all: Conversations,
    agent: workspace.Agent,
    job: Text = "",
) -> Option<Message> (icon: .pencil, label: "Start a sub-agent", did: "asked for a sub-agent") {
    require job.trim() != "" "Say what the job is first"
    let who = agent_member(agent)
    match who {
        .none => .none,
        .some(person) => .some(
            write_to(all, who: person, body: RichText("Start a sub-agent for this job: {job}")),
        ),
    }
}

/// Starting a sub-agent: the job in the person's words, handed to the assistant in the
/// conversation the person already follows it in. The words are the request an assistant's turn
/// reads, so a job started here and one typed into the conversation are the same.
view start_sub_agent(all: Conversations) {
    state job: Text = ""
    let roster = workspace.agents
    match assistant(roster) {
        .none => no_assistant(all, roster),
        .some(a) => {
            ui.NavShell(content_kind: .page, title: "Start a sub-agent", actions: []) {
                content: {
                    ui.Scroll(fill_height: true) {
                        page {
                            stack(gap: .group) {
                                text(
                                    "{a.name} starts it in your conversation and reports progress there.",
                                    role: .caption,
                                    secondary: true,
                                )
                                ui.TextInput(
                                    bind: job,
                                    lines: 3,
                                    placeholder: "Describe the task",
                                    autofocus: true,
                                ) {
                                    // The request stands in the conversation with the assistant, so the window
                                    // follows it there: the person sees what they started and the sub-agent's
                                    // reports where they arrive.
                                    on submit: {
                                        let _ = ask_for_sub_agent(all, agent: a, job: job)
                                        match direct_of(
                                            all,
                                            people_of(
                                                invoker.principal(),
                                                agent_member(a) ?? invoker,
                                            ),
                                        ) {
                                            .some(d) => open(d),
                                            // The assistant has no member to talk to yet: the form stays as it is.
                                            .none => set(job, job),
                                        }
                                    }
                                }
                                ui.Button("Start", icon: .play, role: .primary) {
                                    on press: {
                                        let _ = ask_for_sub_agent(all, agent: a, job: job)
                                        match direct_of(
                                            all,
                                            people_of(
                                                invoker.principal(),
                                                agent_member(a) ?? invoker,
                                            ),
                                        ) {
                                            .some(d) => open(d),
                                            // The assistant has no member to talk to yet: the form stays as it is.
                                            .none => set(job, job),
                                        }
                                    }
                                } as start_sub_agent
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What stands where the assistant would while the workspace keeps none: the one step that
/// makes it, through the workspace's own record of its agents.
// The entry fills the action's job with what is typed; typing enter starts it.
view no_assistant(all: Conversations, record: workspace.WorkspaceAgent) {
    // A record the session has not published here yet is not a workspace without an assistant:
    // a reading that has not arrived reads as none of its fields, so the pane says it could not
    // be read until it comes, and the empty state stands only once the record answered.
    std.readable(of: workspace.agents, message: "The workspace's agents could not be read") {
        // A try the workspace refused says why in the empty state's own sentence, and stands
        // until it works.
        ui.EmptyState(
            "You have no assistant in this workspace",
            icon: .bot,
            message: if all.assistant_trouble != "" {
                all.assistant_trouble
            } else {
                "Create an assistant to delegate tasks and follow progress in Direct messages."
            },
            error: all.assistant_trouble != "",
            action: "Create assistant",
        ) {
            on act: create_assistant(all, record)
        } as create_assistant
    }
}

/// Makes the workspace's assistant, through its own record of its agents, as the person: a
/// workspace whose grants refuse it answers with a sentence, not the record's refusal as it
/// comes.
action create_assistant(all: Conversations, record: workspace.WorkspaceAgent) (
    icon: .bot,
    label: "Create assistant",
) {
    match try workspace.create_agent(record, name: "Assistant") {
        // The record made it: what an earlier try said is no longer news.
        .ok => {
            all.assistant_trouble = ""
        }
        .err(trouble) => {
            all.assistant_trouble = "The assistant could not be created: {trouble}"
        }
    }
}

/// The member the workspace's assistant stands in as, while the workspace keeps one.
fn assistant_member(roster: workspace.WorkspaceAgent) -> Option<Actor> {
    match assistant(roster) {
        .none => .none,
        .some(a) => agent_member(a),
    }
}

/// Opens the settings where the workspace's agents choose the model they plan with.
action open_model_settings(all: Conversations) (icon: .settings, label: "Open the model settings") {
    session.open_settings(link: "settings://agent_models")
}

/// The sidebar: channels outside any category first, then each category with its channels.
/// Choosing one shows it beside the sidebar. Each place is keyed by the conversation's id, so a
/// rename keeps the place chosen and two conversations called the same stay apart.
view sidebar(all: Conversations) {
    state shown: Text = ""
    // Whether the keyboard reference is open.
    state help: Bool = false
    // What the person is writing and has not sent, read once: each conversation's row says the
    // first line of its draft, so a half-written message is found again rather than lost in a
    // composer the person has to remember to open.
    let writing = all.drafts.filter(d -> writes_in(d, invoker))
    let unread_total = unread_conversations(all, invoker).len()
    // Choosing a person makes their conversation and shows it here: the window opens what the
    // action made as a conversation of its own.
    on show(d: Direct): open(d)
    // A voice channel shown in the window is its call: a window asked to join one joins it as it
    // comes up, and takes the ask back so no other window joins it again; shown for any other
    // reason it opens as the person opening it does, joining nothing.
    on show(v: VoiceChannel): if join_asked(root Conversations, v) {
        open(v).then(join_call(v)).then(call_joined(root Conversations))
    } else { open(v) }
    // A sub-agent shows as the conversation it works in, its own under Direct messages.
    on show(a: workspace.Agent): match agent_member(a) {
        .some(who) => message_person(root Conversations, who),
        .none => set(shown, "/assistant/sub-agents")
            .then(open(root Conversations, view: sub_agents)),
    }
    // The assistant's places, which search, a link and an agent open as the sidebar does. The
    // main chat is the conversation with the assistant; with none yet, supervision says how to
    // make one.
    on show main_chat "Main chat": match assistant_member(workspace.agents) {
        .some(who) => message_person(all, who),
        .none => set(shown, "/assistant/supervision").then(open(all, view: supervision)),
    }
    on show sub_agents "Sub-agents": set(shown, "/assistant/sub-agents")
        .then(open(all, view: sub_agents))
    on show start_sub_agent "Start a sub-agent": set(shown, "/assistant/start")
        .then(open(all, view: start_sub_agent))
    on show supervision "Supervision": set(shown, "/assistant/supervision")
        .then(open(all, view: supervision))
    ui.NavShell(content_kind: .page, sidebar_title: "Channels") {
        sidebar_actions: {
            ui.Button("New category", icon: .folder_plus, icon_only: true) {
                on press: new_category(all)
            }
            ui.Button("New channel", icon: .hash, icon_only: true, key: "Ctrl+Shift+N") {
                on press: new_channel(all)
            }
            ui.Button("New voice channel", icon: .volume_2, icon_only: true, key: "Ctrl+Shift+V") {
                on press: new_voice_channel(all)
            }
            ui.Button(
                "",
                icon: .circle_help,
                icon_only: true,
                accessible_name: std.say("Keyboard shortcuts"),
                keys: ["?"],
            ) {
                on press: set(help, true)
            }
        }
        sidebar: {
            let has_text_channels = all.channels.any(
                x -> match x {
                    c: Category => false,
                    ch: TextChannel => not ch.archived,
                    v: VoiceChannel => false,
                    d: Direct => false,
                },
            )
            let has_voice_channels = all.channels.any(
                x -> match x {
                    c: Category => false,
                    ch: TextChannel => false,
                    v: VoiceChannel => true,
                    d: Direct => false,
                },
            )
            let has_direct = all.channels.any(
                x -> match x {
                    c: Category => false,
                    ch: TextChannel => false,
                    v: VoiceChannel => false,
                    d: Direct => d.people.contains(invoker),
                },
            )
            ui.NavList(selected: shown) {
                ui.NavItem("/unread", "Unread", icon: .inbox, count: unread_total) {
                    on select: set(shown, "/unread").then(open(all, view: unread))
                }
                for item in all.channels {
                    match item {
                        c: Category => {
                            ui.NavSection(c.name, collapsible: true, item: c) {
                                // What is done to the group itself stays on the group:
                                // its heading's menu, not a place in it.
                                menu: {
                                    ui.MenuItem("New text channel", icon: .hash) {
                                        on choose: new_channel(all, category: .some(c))
                                    }
                                    ui.MenuItem("New voice channel", icon: .volume_2) {
                                        on choose: new_voice_channel(all, category: .some(c))
                                    }
                                    if moderates(invoker) {
                                        ui.MenuSeparator()
                                        ui.MenuItem("Rename category", icon: .pencil) {
                                            on choose: rename_category(c)
                                        }
                                        ui.MenuItem("Move up", icon: .arrow_up) {
                                            on choose: move_category(
                                                all,
                                                c,
                                                at: (all.channels.index_of(c) ?? 0) - 1,
                                            )
                                        }
                                        ui.MenuItem("Move down", icon: .arrow_down) {
                                            on choose: move_category(
                                                all,
                                                c,
                                                at: (all.channels.index_of(c) ?? 0) + 1,
                                            )
                                        }
                                        ui.MenuSeparator()
                                        ui.MenuItem(
                                            "Delete category",
                                            icon: .trash,
                                            destructive: true,
                                        ) {
                                            on choose: delete_category(all, c)
                                        }
                                    }
                                }
                                for x in c.channels {
                                    match x {
                                        ch: TextChannel => {
                                            if not ch.archived {
                                                ui.NavItem(
                                                    ch.id(),
                                                    ch.name,
                                                    icon: .hash,
                                                    item: ch,
                                                    count: unread_of_channel(ch),
                                                    secondary: draft_line(writing, ch),
                                                    mentions: mentions(ch),
                                                ) {
                                                    menu: {
                                                        ui.MenuItem(
                                                            "Rename channel",
                                                            icon: .pencil,
                                                        ) {
                                                            on choose: rename_channel(ch)
                                                        }
                                                        ui.MenuItem(
                                                            "Set the topic",
                                                            icon: .file_text,
                                                        ) {
                                                            on choose: set_topic(ch)
                                                        }
                                                        ui.MenuItem(
                                                            if ch.archived {
                                                                "Restore channel"
                                                            } else { "Archive channel" },
                                                            icon: .archive,
                                                        ) {
                                                            on choose: archive_channel(
                                                                ch,
                                                                archived: not ch.archived,
                                                            )
                                                        }
                                                    }
                                                    on select: set(shown, ch.id()).then(open(ch))
                                                }
                                            }
                                        }
                                        v: VoiceChannel => {
                                            // A voice channel, and under it who is in
                                            // its call now.
                                            let key = v.id()
                                            let in_call = call_members(v)
                                            ui.NavItem(
                                                key,
                                                v.name,
                                                icon: .volume_2,
                                                item: v,
                                                count: in_call.len(),
                                            ) {
                                                menu: {
                                                    ui.MenuItem("Join voice", icon: .phone) {
                                                        on choose: set(shown, key)
                                                            .then(
                                                                open(v),
                                                            )
                                                            .then(
                                                                join_call(v),
                                                            )
                                                    }
                                                    if moderates(invoker) {
                                                        ui.MenuSeparator()
                                                        ui.MenuItem(
                                                            "Rename voice channel",
                                                            icon: .pencil,
                                                        ) {
                                                            on choose: rename_voice_channel(v)
                                                        }
                                                        ui.MenuItem(
                                                            "Delete voice channel",
                                                            icon: .trash,
                                                            destructive: true,
                                                        ) {
                                                            on choose: delete_channel(c, v)
                                                        }
                                                    }
                                                }
                                                on select: set(shown, key).then(open(v))
                                            }
                                            for m in in_call {
                                                ui.NavItem(
                                                    "{key}/{m.who.id()}",
                                                    m.who.name()
                                                        ?? phrase("tilolang-unnamed-member"),
                                                    person: m.who,
                                                    speaking: m.speaking,
                                                    secondary: call_state(m),
                                                    parent: key,
                                                ) {
                                                    on select: set(shown, key).then(open(v))
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ch: TextChannel => {}
                        v: VoiceChannel => {}
                        d: Direct => {}
                    }
                }
                if has_text_channels {
                    ui.NavSection("Channels", collapsible: true) {
                        menu: {
                            ui.MenuItem("New text channel", icon: .hash) {
                                on choose: new_channel(all)
                            }
                        }
                        for item in all.channels {
                            match item {
                                c: Category => {}
                                ch: TextChannel => {
                                    if not ch.archived {
                                        ui.NavItem(
                                            ch.id(),
                                            ch.name,
                                            icon: .hash,
                                            item: ch,
                                            count: unread_of_channel(ch),
                                            secondary: draft_line(writing, ch),
                                            mentions: mentions(ch),
                                        ) {
                                            menu: {
                                                ui.MenuItem("Rename channel", icon: .pencil) {
                                                    on choose: rename_channel(ch)
                                                }
                                                ui.MenuItem("Set the topic", icon: .file_text) {
                                                    on choose: set_topic(ch)
                                                }
                                                ui.MenuItem(
                                                    if ch.archived {
                                                        "Restore channel"
                                                    } else { "Archive channel" },
                                                    icon: .archive,
                                                ) {
                                                    on choose: archive_channel(
                                                        ch,
                                                        archived: not ch.archived,
                                                    )
                                                }
                                            }
                                            on select: set(shown, ch.id()).then(open(ch))
                                        }
                                    }
                                }
                                v: VoiceChannel => {}
                                d: Direct => {}
                            }
                        }
                    }
                }
                if has_voice_channels {
                    ui.NavSection("Voice", collapsible: true) {
                        menu: {
                            ui.MenuItem("New voice channel", icon: .volume_2) {
                                on choose: new_voice_channel(all)
                            }
                        }
                        for item in all.channels {
                            match item {
                                c: Category => {}
                                ch: TextChannel => {}
                                v: VoiceChannel => {
                                    let key = v.id()
                                    let in_call = call_members(v)
                                    ui.NavItem(
                                        key,
                                        v.name,
                                        icon: .volume_2,
                                        item: v,
                                        count: in_call.len(),
                                    ) {
                                        menu: {
                                            ui.MenuItem("Join voice", icon: .phone) {
                                                on choose: set(shown, key)
                                                    .then(
                                                        open(v),
                                                    )
                                                    .then(
                                                        join_call(v),
                                                    )
                                            }
                                            if moderates(invoker) {
                                                ui.MenuSeparator()
                                                ui.MenuItem("Rename voice channel", icon: .pencil) {
                                                    on choose: rename_voice_channel(v)
                                                }
                                                ui.MenuItem(
                                                    "Delete voice channel",
                                                    icon: .trash,
                                                    destructive: true,
                                                ) {
                                                    on choose: delete_channel(all, v)
                                                }
                                            }
                                        }
                                        on select: set(shown, key).then(open(v))
                                    }
                                    for m in in_call {
                                        ui.NavItem(
                                            "{key}/{m.who.id()}",
                                            m.who.name() ?? phrase("tilolang-unnamed-member"),
                                            person: m.who,
                                            speaking: m.speaking,
                                            secondary: call_state(m),
                                            parent: key,
                                        ) {
                                            on select: set(shown, key).then(open(v))
                                        }
                                    }
                                }
                                d: Direct => {}
                            }
                        }
                    }
                }
                ui.NavSection("Assistant", collapsible: true) {
                    ui.NavItem("/assistant/sub-agents", "Sub-agents", icon: .bot) {
                        on select: set(shown, "/assistant/sub-agents")
                            .then(open(all, view: sub_agents))
                    }
                    ui.NavItem("/assistant/supervision", "Supervision", icon: .gauge) {
                        on select: set(shown, "/assistant/supervision")
                            .then(open(all, view: supervision))
                    }
                }
                // Everyone in the workspace, on a page of their own, alongside active DMs and
                // Notes to self: the sidebar lists the conversations a person has, never every
                // member, so a workspace with a thousand of them keeps its channels in sight.
                if not workspace.members.people.is_empty() or has_direct {
                    ui.NavSection("Direct messages", collapsible: true) {
                        if not workspace.members.people.is_empty() {
                            ui.NavItem("/people", "Everyone", icon: .users) {
                                on select: set(shown, "/people").then(open(all, view: people))
                            }
                        }
                        for item in all.channels {
                            match item {
                                c: Category => {}
                                ch: TextChannel => {}
                                v: VoiceChannel => {}
                                d: Direct => {
                                    // A direct conversation reads as the other person's row: their
                                    // avatar and presence. The conversation with yourself is your
                                    // notes, and says so. One you are not in is not yours to see.
                                    if d.people.contains(invoker) {
                                        if let other = other_in(d, invoker) {
                                            ui.NavItem(
                                                d.id(),
                                                other.name() ?? phrase("tilolang-unnamed-member"),
                                                person: other,
                                                item: d,
                                                count: unread_of(d),
                                                secondary: draft_line(writing, d),
                                                mentions: mentions(d),
                                            ) {
                                                on select: set(shown, d.id()).then(open(d))
                                            }
                                        } else {
                                            ui.NavItem(
                                                d.id(),
                                                "Notes to self",
                                                icon: .bookmark,
                                                item: d,
                                                count: unread_of(d),
                                                secondary: draft_line(writing, d),
                                                mentions: mentions(d),
                                            ) {
                                                on select: set(shown, d.id()).then(open(d))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // What people reported, for those who decide it: every report of the
                // workspace on one page, the open ones to decide.
                if moderates(invoker) {
                    ui.NavSection("Moderation") {
                        ui.NavItem("/reports", "Reports", icon: .flag) {
                            on select: set(shown, "/reports").then(open(all, view: reports))
                        }
                    }
                }
                // Who is looking, at the foot of the places: a person without a name reads
                // as you, never as the key the workspace knows them by. Choosing it opens
                // the conversation with yourself.
                ui.NavItem("/me", invoker.name() ?? "You", person: invoker) {
                    on select: set(shown, "/me").then(message_person(all, invoker))
                }
            }
        }
        content: {
            // What stands where a conversation would, while the places have one to choose. A
            // workspace holding no channel says what is missing here, where the first one would
            // stand.
            if all.channels.is_empty() {
                stack(gap: .group, padding: .section, align: .center, fill) {
                    spacer()
                    ui.EmptyState(
                        "No channels yet",
                        icon: .hash,
                        message: "Channels are where your workspace talks, each one a topic.",
                        inline: true,
                    )
                    spacer()
                }
            } else {
                ui.EmptyState("No channel open", icon: .hash)
            }
        }
    }
    if help {
        shortcuts_sheet(help)
    }
}

/// The keyboard reference: what a press does in Chat.
view shortcuts_sheet(open: State<Bool>) {
    ui.ModalDialog(
        title: "Keyboard shortcuts",
        icon: .circle_help,
        open: open,
        secondary: "Close",
    ) {
        on act_secondary: set(open, false)
        on dismiss: set(open, false)
        stack(gap: .related, padding: .related) {
            ui.KeyHints {
                ui.KeyHint(["Ctrl+Shift+N"], "New channel")
                ui.KeyHint(["Ctrl+Shift+V"], "New voice channel")
                ui.KeyHint(["Ctrl+Shift+T"], "Toggle threads drawer")
                ui.KeyHint(["Ctrl+Shift+P"], "Toggle pinned messages")
                ui.KeyHint(["Ctrl+Shift+I"], "Toggle channel members")
                ui.KeyHint(["Ctrl+Shift+M"], "Mute or unmute in a voice call")
                ui.KeyHint(["Enter"], "Send message")
                ui.KeyHint(["Shift+Enter"], "New line")
                ui.KeyHint(["@"], "Mention someone")
                ui.KeyHint(["?"], "Show this reference")
                ui.KeyHint(["Esc"], "Close this list")
            }
        }
    }
}

/// A text channel: its messages, a header for pins/threads/members, a docked inspector drawer
/// for threaded replies, pins, and member presence, and a composer that can answer any message.
view channel(c: TextChannel) {
    state replying: Option<Message> = .none
    state editing: Option<Message> = .none
    state revised: RichText = RichText("")
    // What the channel's trailing drawer shows: "", "threads", "pins", or "members".
    state drawer: Text = ""
    // The thread currently open inside the trailing drawer.
    state active_thread: Option<Thread> = .none
    state thread_replying: Option<Message> = .none
    let all = root Conversations
    let pinned_count = c.messages.filter(m -> m.pinned).len()
    let reader_count = members(c).len()
    let topic = c.topic != "" and not c.messages.is_empty()
    let paired = topic and space.width >= 50.0 and space.rem <= 14.0
    ui.NavShell(
        content_kind: .page,
        title: meta(c).title,
        inspector_collapse: .drawer,
        inspector_open: drawer != "",
    ) {
        leading: {
            if paired {
                stack(gap: .none) {
                    ui.Text(meta(c).title, role: .heading, lines: 1, truncate)
                    ui.Text(c.topic, role: .caption, secondary: true, lines: 1, truncate)
                }
            }
        }
        actions: {
            ui.Button(
                if c.threads.is_empty() { "Threads" } else { "Threads ({c.threads.len()})" },
                icon: .message_square,
                role: .plain,
                toggled: drawer == "threads",
                key: "Ctrl+Shift+T",
            ) {
                on press: set(drawer, if drawer == "threads" { "" } else { "threads" })
            }
            ui.Button(
                if pinned_count == 0 { "Pins" } else { "Pins ({pinned_count})" },
                icon: .pin,
                role: .plain,
                toggled: drawer == "pins",
                key: "Ctrl+Shift+P",
            ) {
                on press: set(drawer, if drawer == "pins" { "" } else { "pins" })
            }
            ui.Button(
                "Members ({reader_count})",
                icon: .users,
                role: .plain,
                toggled: drawer == "members",
                key: "Ctrl+Shift+I",
            ) {
                on press: set(drawer, if drawer == "members" { "" } else { "members" })
            }
            ui.SearchButton()
        }
        menu: {
            ui.ContextMenu {
                ui.MenuItem("Rename channel", icon: .pencil) {
                    on choose: rename_channel(c)
                }
                ui.MenuItem("Set the topic", icon: .file_text) {
                    on choose: set_topic(c)
                }
                ui.MenuItem(
                    if c.archived { "Restore channel" } else { "Archive channel" },
                    icon: .archive,
                ) {
                    on choose: archive_channel(c, archived: not c.archived)
                }
                if moderates(invoker) {
                    ui.MenuSeparator()
                    ui.MenuItem("Move up", icon: .arrow_up) {
                        on choose: move_channel(all, c, at: (all.channels.index_of(c) ?? 0) - 1)
                    }
                    ui.MenuItem("Move down", icon: .arrow_down) {
                        on choose: move_channel(all, c, at: (all.channels.index_of(c) ?? 0) + 1)
                    }
                    ui.MenuItem("Delete channel", icon: .trash, destructive: true) {
                        on choose: delete_channel(all, c)
                    }
                }
            }
        }
        content: {
            ui.Docked {
                foot: {
                    stack {
                        typing_here(c)
                        if let d = all.drafts.find(
                                x -> x.conversation == c and writes_in(x, invoker),
                            ) {
                            composer(c, c.messages, d, replying, "Message #{c.name}")
                        } else {
                            // An embedded channel can appear before the window opens a draft.
                            ui.Button("Message #{c.name}", icon: .pencil, role: .plain) {
                                on press: open(c)
                            }
                        }
                    }
                }
                stack(fill, gap: .none) {
                    if topic and not paired {
                        row(gap: .related, align: .center, padding: .related) {
                            text(c.topic, role: .caption, secondary: true, fill: 1.0, truncate)
                        }
                        divider()
                    }
                    if c.messages.is_empty() {
                        ui.EmptyState(
                            "Welcome to #{c.name}",
                            icon: .hash,
                            message: if c.topic != "" {
                                c.topic
                            } else { "This is the start of #{c.name}." },
                        )
                    } else {
                        ui.VirtualList(
                            follow_end: true,
                            page_column: true,
                            unseen_from: first_unseen(c),
                        ) {
                            for m in c.messages {
                                let made = created(m)
                                ui.ListItem(
                                    item: m,
                                    author: writer_of(m),
                                    time: made?.at,
                                    read_by: seen_by(c, m),
                                ) {
                                    channel_message(c, m, c.messages, replying, editing, revised)
                                }
                            }
                        }
                    }
                }
            }
        }
        inspector: {
            if drawer == "members" {
                channel_members(c)
            } else {
                channel_drawer(c, drawer, active_thread, thread_replying)
            }
        }
    }
}

/// Threaded replies and pinned messages in the channel drawer. Members use the channel’s shared list.
template view channel_drawer(
    c: TextChannel,
    drawer: State<Text>,
    active_thread: State<Option<Thread>>,
    thread_replying: State<Option<Message>>,
) {
    let all = root Conversations
    ui.Scroll(fill_height: true) {
        stack(padding: .group, gap: .related) {
            if drawer == "threads" {
                if let t = active_thread {
                    row(gap: .tight, align: .center) {
                        ui.Button("All threads", icon: .arrow_left, role: .plain, size: .small) {
                            on press: set(active_thread, .none)
                        }
                        spacer()
                        ui.Button(
                            "Open full page",
                            icon: .external_link,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: open(t)
                        }
                    }
                    text(t.name, role: .heading)
                    for m in t.messages {
                        ui.Card(item: m, title: meta(m).title) {
                            said(m)
                        }
                    }
                    if let td = all.drafts.find(x -> x.conversation == t and writes_in(x, invoker)) {
                        composer(t, t.messages, td, thread_replying, "Reply in thread")
                    }
                } else if c.threads.is_empty() {
                    ui.EmptyState(
                        "No threads yet",
                        icon: .message_square,
                        message: "Start a thread from any message to keep side discussions focused.",
                    )
                } else {
                    for t in c.threads {
                        ui.ListRow(
                            t.name,
                            secondary: if t.messages.len() == 1 {
                                "1 reply"
                            } else { "{t.messages.len()} replies" },
                            icon: .message_square,
                            item: t,
                        ) {
                            on activate: prepare_thread_draft(all, t)
                                .then(set(active_thread, .some(t)))
                        }
                    }
                }
            } else if drawer == "pins" {
                let pinned = c.messages.filter(m -> m.pinned)
                if pinned.is_empty() {
                    ui.EmptyState(
                        "Nothing pinned yet",
                        icon: .pin,
                        message: "Pin a message from its menu to keep it here for everyone.",
                    )
                } else {
                    for m in pinned {
                        ui.Card(item: m, title: meta(m).title) {
                            stack(gap: .tight) {
                                for f in m.attachments {
                                    ui.Link(f.blob, label: f.name)
                                }
                                said(m)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A direct conversation: the same messages and composer as a channel, with the person's name
/// over it.
view direct(d: Direct) {
    state replying: Option<Message> = .none
    state editing: Option<Message> = .none
    state revised: RichText = RichText("")
    let all = root Conversations
    std.transcript_by(d, d.messages, author: m -> writer_of(m), unread: first_unseen(d)) { m ->
        direct_message(d, m, d.messages, replying, editing, revised)
        composer: {
            direct_typing_here(d)
            if d.people.any(p -> p.kind() == .agent) {
                row(distribute: .end) {
                    model_switcher(d.messages)
                }
            }
            if let writing = all.drafts.find(x -> x.conversation == d and writes_in(x, invoker)) {
                composer(
                    d,
                    d.messages,
                    writing,
                    replying,
                    if let other = other_in(d, invoker) {
                        "Message {other.name() ?? phrase("tilolang-unnamed-member")}"
                    } else { "Message {d.name}" },
                    agent: d.people.any(p -> p.kind() == .agent),
                )
            }
        }
    }
}

/// Preview the latest message while a channel has unread work. An empty
/// excerpt (for instance an attachment) leaves the topic in its place.
view channel_summary(c: TextChannel) {
    let latest = if first_unseen(c) != .none { c.messages.last() } else { .none }
    let line = if let m = latest { m.body.excerpt } else { "" }
    row(c.name, secondary: if line.trim() != "" { line } else { c.topic }, icon: .hash)
}

/// A channel's pinned messages, as a page of their own: each as it was written, with what came
/// with it, so what the workspace keeps at hand is read without scrolling back to it. Choosing
/// one opens the conversation it stands in.
view pins(c: TextChannel) {
    let pinned = c.messages.filter(m -> m.pinned)
    std.page(c) {
        content: {
            if pinned.is_empty() {
                ui.EmptyState(
                    "Nothing pinned yet",
                    icon: .pin,
                    message: "Pin a message from its menu to keep it here for everyone.",
                )
            } else {
                for m in pinned {
                    ui.Card(item: m, title: meta(m).title) {
                        stack(gap: .tight) {
                            for f in m.attachments {
                                ui.Link(f.blob, label: f.name)
                            }
                            said(m)
                        }
                        on activate: open(c)
                    }
                }
            }
        }
    }
}

/// Who is in a channel: whoever the workspace lets read it, never a list Chat keeps. A moderator
/// lets someone in or keeps them out here, and that is the workspace's own grant on the channel,
/// admitted by its grants on granting and revoking: the same change whatever app makes it, and
/// every device decides who reads the channel by it.
view channel_members(c: TextChannel) {
    let all = root Conversations
    let readers = members(c)
    let others = workspace.members.people.filter(p -> not readers.contains(p))
    ui.Scroll(fill_height: true) {
        stack(padding: .group, gap: .related) {
            ui.Section("Members") {
                for p in readers {
                    row(gap: .related, align: .center) {
                        avatar(p)
                        stack(fill: 1.0, gap: .none) {
                            text(p.name() ?? phrase("tilolang-unnamed-member"), role: .label)
                            if p.kind() == .agent {
                                text("Agent", role: .caption, secondary: true)
                            }
                        }
                        if p != invoker {
                            ui.Button(
                                "Message",
                                icon: .message_square,
                                icon_only: true,
                                role: .plain,
                            ) {
                                on press: message_person(all, p)
                            }
                        }
                        if moderates(invoker) and p != invoker and p.kind() == .person {
                            ui.Button(
                                "Remove",
                                icon: .user_minus,
                                size: .small,
                                role: .destructive,
                            ) {
                                on press: workspace.revoke_read(
                                    workspace.members,
                                    resource: c,
                                    member: p,
                                )
                            }
                        }
                    }
                }
            }
            if moderates(invoker) and not others.is_empty() {
                ui.Section("Not in the channel") {
                    for p in others.filter(p -> p.kind() == .person) {
                        row(gap: .related, align: .center) {
                            avatar(p)
                            text(
                                p.name() ?? phrase("tilolang-unnamed-member"),
                                role: .label,
                                fill: 1.0,
                            )
                            ui.Button("Add", icon: .user_plus, size: .small) {
                                on press: workspace.grant_read(
                                    workspace.members,
                                    resource: c,
                                    member: p,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Someone of the workspace, chosen where they show (a message's author, a row of the people):
/// the system's card of them, with what Chat does with someone: writing to them, reporting them,
/// and, for a moderator, banning them. A card of the person at the window offers none of these.
view about_person(who: Actor) {
    ui.PopoverButton(
        "About {who.name() ?? phrase("tilolang-unnamed-member")}",
        icon: .user,
        icon_only: true,
    ) {
        person_card_of(who)
    }
}

/// The card of `who` with what Chat does with someone: what a person's popover holds wherever
/// they were chosen, an author's button or a face among a message's reactions.
view person_card_of(who: Actor) {
    let all = root Conversations
    std.person_card(who) {
        if who != invoker {
            ui.Button("Message", icon: .message_circle, size: .small) {
                on press: message_person(all, who)
            }
            button(report_person(all, who))
            if moderates(invoker) {
                button(ban(all, who))
            }
        }
    }
}

/// Everyone in the workspace, each with their face, and the way to the conversation with them: a
/// workspace's people are its membership's, never a list Chat keeps, and one with many members
/// reaches any of them here rather than from a sidebar that would hold them all.
view people(all: Conversations) {
    ui.NavShell(content_kind: .page, title: "People") {
        content: {
            ui.Scroll(fill_height: true) {
                page {
                    for p in workspace.members.people {
                        row(gap: .related, align: .center) {
                            avatar(p)
                            stack(fill: 1.0, gap: .none) {
                                text(p.name() ?? phrase("tilolang-unnamed-member"), role: .label)
                                if p.kind() == .agent {
                                    text("Agent", role: .caption, secondary: true)
                                }
                            }
                            about_person(p)
                            if p != invoker {
                                ui.Button("Message", icon: .message_circle, size: .small) {
                                    on press: message_person(all, p)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Every report of the workspace, for its moderators: the people reported, then each channel's,
/// thread's and direct conversation's, each with who it is about, what they wrote, why it was
/// reported, and what was decided. An open one is decided here, a decided one overturned.
view reports(all: Conversations) {
    ui.NavShell(content_kind: .page, title: "Reports") {
        content: {
            ui.Scroll(fill_height: true) {
                page {
                    if not moderates(invoker) {
                        ui.EmptyState("Only moderators read reports", icon: .shield)
                    } else {
                        for r in all.reports {
                            report_row(r, "")
                        }
                        for x in all.channels {
                            match x {
                                c: Category => {
                                    for y in c.channels {
                                        match y {
                                            ch: TextChannel => channel_reports(ch),
                                            v: VoiceChannel => {}
                                        }
                                    }
                                }
                                ch: TextChannel => channel_reports(ch),
                                v: VoiceChannel => {}
                                d: Direct => {
                                    for r in d.reports {
                                        report_row(r, "")
                                    }
                                    for t in d.threads {
                                        for r in t.reports {
                                            report_row(r, t.name)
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

/// The reports of a channel and its threads, each under the place it was filed in.
view channel_reports(ch: TextChannel) {
    for r in ch.reports {
        report_row(r, "#{ch.name}")
    }
    for t in ch.threads {
        for r in t.reports {
            report_row(r, t.name)
        }
    }
}

/// One report as a moderator reads it: who it is about and where, what they wrote and why it
/// was reported, and what was decided or why that was overturned, with the one thing to do next.
view report_row(r: Report, place: Text) {
    row(gap: .related, align: .start) {
        if let p = r.person {
            avatar(p)
        }
        stack(fill: 1.0, gap: .tight) {
            if let p = r.person {
                text(
                    if place == "" {
                        p.name() ?? phrase("tilolang-unnamed-member")
                    } else {
                        "{p.name() ?? phrase("tilolang-unnamed-member")} in {place}"
                    },
                    role: .label,
                )
            }
            if r.said != "" {
                text(r.said, secondary: true)
            }
            if r.reason != "" {
                text("Reported: {r.reason}", role: .caption)
            }
            if r.overturned != "" {
                text("Overturned: {r.overturned}", role: .caption, secondary: true)
            } else if r.decision != "" {
                text("Decided: {r.decision}", role: .caption, secondary: true)
            }
        }
        if report_open(r) {
            button(decide(r))
            if not r.banned and r.person != .none {
                button(ban_reported(r))
            }
        } else {
            button(overturn(r))
        }
    }
}

/// A voice channel: the system's call, with this channel as its place. Joining plays each person
/// at the level this device keeps for them, and beside each person is how loud they play here.
view voice(v: VoiceChannel) {
    let levels = hearing.people.map(h -> set_call_volume(v, h.who, played(h).to_float()))
    // The steps this device was asked to take from outside this window — the shell's roster, a
    // script, a palette — are taken as the window shows the channel, each once: a call step is
    // only ever taken from a window, so the ask waited for this one.
    for a in calling.asks.filter(x -> x.channel == v.id()) {
        after 0s: call_asked(calling, a).then(call_step(v, a))
    }
    std.call(v, join: .some(join_call(v).then(levels.many()))) { m ->
        hearing_menu(v, m.who)
    }
}

/// How this device plays `who` in the call held on `v`, as a menu named by it: silenced for the
/// person alone, or a level from nothing to twice as loud. A choice is kept for the device and
/// played at once.
view hearing_menu(v: VoiceChannel, who: Actor) {
    let heard = heard_of(who)
    stack(min: 8rem, max: 14rem) {
        ui.MenuButton(
            if heard.silenced { "Muted for you" } else { "Volume {heard.percent}%" },
            icon: if played(heard) == 0 { .volume_x } else { .volume_2 },
        ) {
            ui.MenuItem("Mute for me", icon: .volume_x, checked: heard.silenced) {
                on choose: silence(hearing, who, on: not heard.silenced)
                    .then(
                        set_call_volume(
                            v,
                            who,
                            if heard.silenced { heard.percent.to_float() } else { 0.0 },
                        ),
                    )
            }
            ui.MenuSeparator()
            for percent in [25, 50, 75, 100, 150, 200] {
                ui.MenuItem(
                    "Volume {percent}%",
                    checked: not heard.silenced and heard.percent == percent,
                ) {
                    on choose: set_hearing(hearing, who, percent)
                        .then(set_call_volume(v, who, percent.to_float()))
                }
            }
        }
    }
}

/// How this device plays `who` in a call, as it keeps it: as they arrive until the person set
/// otherwise here.
fn heard_of(who: Actor) -> Heard {
    hearing.people.find(h -> h.who == who) ?? Heard(who: who)
}

/// How loud this device plays a person, in percent of as they arrive: nothing while silenced.
fn played(h: Heard) -> Int {
    if h.silenced { 0 } else { h.percent }
}

/// Plays `who` in calls on this device at `percent` of as they arrive, and hears them again if
/// they were silenced. Only this device plays them so; nobody else hears a difference.
action set_hearing(h: Hearing, who: Actor, percent: Int) (
    icon: .volume_2,
    label: "Set how loud someone plays",
    did: "set how loud someone plays",
) {
    require percent >= 0 and percent <= 200 "A level is between 0 and 200 percent"
    if let had = h.people.find(x -> x.who == who) {
        had.percent = percent
        had.silenced = false
    } else {
        h.people.insert(Heard(who: who, percent: percent))
    }
}

/// Silences `who` in calls on this device, or hears them again at the level they had. Only
/// this person stops hearing them; everyone else in the call still does.
action silence(h: Hearing, who: Actor, on: Bool = true) (
    icon: .volume_x,
    label: "Mute someone for me",
    did: "muted someone for themselves",
) {
    if let had = h.people.find(x -> x.who == who) {
        had.silenced = on
    } else if on {
        h.people.insert(Heard(who: who, silenced: true))
    }
}

/// A voice channel as another app's page summarizes it: its name, and who is in its call.
view voice_summary(v: VoiceChannel) {
    let people = call_members(v)
    row(
        v.name,
        secondary: if people.is_empty() {
            ""
        } else if people.len() == 1 { "1 in the call" } else { "{people.len()} in the call" },
        icon: .volume_2,
    )
}

/// A direct conversation as another app's page summarizes it: whose it is, the last thing said in
/// it and how many of its messages the person looking has not read. The conversation with
/// yourself is your notes, as the sidebar names it.
view direct_summary(d: Direct) {
    let last = d.messages.last()
    let unread = unread_of(d)
    row(
        if let other = other_in(d, invoker) {
            other.name() ?? phrase("tilolang-unnamed-member")
        } else { "Notes to self" },
        secondary: if let m = last { m.body.excerpt } else { "" },
        badge: if unread > 0 { "{unread}" } else { "" },
        icon: .message_circle,
    )
}

/// A category as another app's page summarizes it: its name and how many channels it holds.
view category_summary(c: Category) {
    row(
        c.name,
        secondary: if c.channels.len() == 1 { "1 channel" } else { "{c.channels.len()} channels" },
        icon: .folder,
    )
}

/// A skill as another app's page summarizes it: what it is called, and the work it is for.
view skill_row(s: Skill) {
    ui.ListRow(title: meta(s).title, secondary: s.work, icon: .sparkles)
}

/// A message of a direct conversation, with what can be done to it on hover.
view direct_message(
    d: Direct,
    m: Message,
    shown: List<Message>,
    replying: State<Option<Message>>,
    editing: State<Option<Message>>,
    revised: State<RichText>,
) {
    message(m, shown, editing, revised)
    if editing != .some(m) {
        ui.HoverToolbar {
            ui.Button("Reply", icon: .reply, icon_only: true) {
                on press: set(replying, m)
            }
            if m.thread == .none {
                button(start_thread(d, m), icon_only: true)
            }
            edit_button(m, editing, revised)
            if answer_ended(m) {
                button(continue_answer(d, m), icon_only: true)
            }
            button(copy_text(m), icon_only: true)
            button(pin(m), icon_only: true)
            if created(m)?.owner != invoker {
                button(report(d, m), icon_only: true)
            }
            if created(m)?.owner == invoker or moderates(invoker) {
                button(delete(d, m), icon_only: true)
            }
            if let w = writer_of(m) {
                about_person(w)
            }
            ui.EmojiPicker {
                on pick(e): react(m, e)
            }
        }
    }
}

/// A message of a channel, with what can be done to it on hover.
view channel_message(
    c: TextChannel,
    m: Message,
    shown: List<Message>,
    replying: State<Option<Message>>,
    editing: State<Option<Message>>,
    revised: State<RichText>,
) {
    message(m, shown, editing, revised)
    if editing != .some(m) {
        ui.HoverToolbar {
            ui.Button("Reply", icon: .reply, icon_only: true) {
                on press: set(replying, m)
            }
            if m.thread == .none {
                button(start_thread(c, m), icon_only: true)
            }
            edit_button(m, editing, revised)
            if answer_ended(m) {
                button(continue_answer(c, m), icon_only: true)
            }
            button(copy_text(m), icon_only: true)
            button(pin(m), icon_only: true)
            if created(m)?.owner != invoker {
                button(report(c, m), icon_only: true)
            }
            if created(m)?.owner == invoker or moderates(invoker) {
                button(delete(c, m), icon_only: true)
            }
            if let w = writer_of(m) {
                about_person(w)
            }
            ui.EmojiPicker {
                on pick(e): react(m, e)
            }
        }
    }
}

/// A thread: its messages and a composer, the same way.
view thread(t: Thread) {
    state replying: Option<Message> = .none
    state editing: Option<Message> = .none
    state revised: RichText = RichText("")
    let all = root Conversations
    std.transcript_by(t, t.messages, author: m -> writer_of(m)) { m ->
        thread_message(t, m, t.messages, replying, editing, revised)
        composer: {
            thread_typing_here(t)
            // Setting the thread aside, or picking it up again, where its talk ends; a set-aside
            // thread says so over the box, which still takes a reply that reopens it.
            row(distribute: .end, gap: .related, align: .center) {
                if t.archived {
                    text(
                        "This thread is archived. A reply reopens it.",
                        role: .caption,
                        secondary: true,
                        fill: 1.0,
                        truncate,
                    )
                }
                ui.Button(
                    if t.archived { "Reopen thread" } else { "Archive thread" },
                    icon: .archive,
                    size: .small,
                    role: .plain,
                ) {
                    on press: archive_thread(t, archived: not t.archived)
                }
            }
            if let d = all.drafts.find(x -> x.conversation == t and writes_in(x, invoker)) {
                composer(t, t.messages, d, replying, "Message {t.name}")
            }
        }
    }
}

/// A message of a thread, with what can be done to it on hover.
view thread_message(
    t: Thread,
    m: Message,
    shown: List<Message>,
    replying: State<Option<Message>>,
    editing: State<Option<Message>>,
    revised: State<RichText>,
) {
    message(m, shown, editing, revised)
    if editing != .some(m) {
        ui.HoverToolbar {
            ui.Button("Reply", icon: .reply, icon_only: true) {
                on press: set(replying, m)
            }
            edit_button(m, editing, revised)
            if answer_ended(m) {
                button(continue_answer(t, m), icon_only: true)
            }
            button(copy_text(m), icon_only: true)
            button(pin(m), icon_only: true)
            if created(m)?.owner != invoker {
                button(report(t, m), icon_only: true)
            }
            if created(m)?.owner == invoker or moderates(invoker) {
                button(delete(t, m), icon_only: true)
            }
            if let w = writer_of(m) {
                about_person(w)
            }
            ui.EmojiPicker {
                on pick(e): react(m, e)
            }
        }
    }
}

/// Keep the conversation visible even when a draft carries many files.
view draft_files(draft: Draft) {
    if not draft.files.is_empty() {
        ui.Scroll(across: true, strip: true, label: "Attachments") {
            row(gap: .tight, align: .center, padding: .tight) {
                for f in draft.files {
                    // Leave the file extension visible beside its remove button.
                    let n = f.name.len()
                    let name = if n > 23 {
                        "{f.name.slice(0, 13)}…{f.name.slice(n - 9, n)}"
                    } else { f.name }
                    ui.Chip(name, icon: .paperclip, description: f.name) {
                        on remove: detach(draft, f)
                    }
                }
            }
        }
    }
}

/// The foot of a conversation: the message being answered, over the input and its send button.
/// `said` is what the conversation holds, whose speakers its `@` drawer offers first.
///
/// In a conversation an agent answers in, a line that reads as a tilolang call
/// (`tasks.add("Buy milk")`) runs as the person's own step rather than being said: every call it
/// makes is theirs, what it answers shows above the composer, and what it changed is in the
/// records it changed. `agent` says the conversation is one with an agent before it answered
/// anything.
view composer(
    to: TextChannel | Thread | Direct,
    said: List<Message>,
    draft: Draft,
    replying: State<Option<Message>>,
    placeholder: Text,
    agent: Bool = false,
) {
    for l in lines_run(to) {
        line_run(l)
    }
    if let r = replying {
        std.reply_banner(r, cancel: set(replying, .none))
    }
    draft_files(draft)
    // While a turn works here, the button that would send stops it instead, until the person
    // types something to say.
    state asked: Int = 0
    state format_ask: Option<Text> = .none
    let stop: Option<Action> = if let t = working_turn(said) {
        .some(host.cancel(t.record))
    } else { .none }
    // Keep the conversation in view on a phone. The editor stays
    // mounted across width changes, including its selection and draft.
    let compact = space.compact
    stack(gap: .tight) {
        if not compact {
            row(gap: .tight, align: .center, wrap: true) {
                ui.Button("Bold", icon: .bold, icon_only: true, role: .plain, size: .small) {
                    on press: set(asked, asked + 1).then(set(format_ask, "bold:{asked + 1}"))
                }
                ui.Button("Italic", icon: .italic, icon_only: true, role: .plain, size: .small) {
                    on press: set(asked, asked + 1).then(set(format_ask, "italic:{asked + 1}"))
                }
                ui.Button("Inline code", icon: .code, icon_only: true, role: .plain, size: .small) {
                    on press: set(asked, asked + 1).then(set(format_ask, "code:{asked + 1}"))
                }
                ui.Button(
                    "Code block",
                    icon: .file_code,
                    icon_only: true,
                    role: .plain,
                    size: .small,
                ) {
                    on press: set(asked, asked + 1).then(set(format_ask, "fence:{asked + 1}"))
                }
                ui.Button("Quote", icon: .quote, icon_only: true, role: .plain, size: .small) {
                    on press: set(asked, asked + 1).then(set(format_ask, "quote:{asked + 1}"))
                }
                spacer()
                share_menu(to, compact, asked, format_ask)
            }
        }
        row(gap: .none, align: .center) {
            if compact {
                share_menu(to, compact, asked, format_ask)
            }
            stack(fill) {
                std.composer_draft(
                    draft,
                    placeholder,
                    if draft.files.is_empty()
                        and (agent or has_agent_turn(said))
                        and reads_as_call(draft.body.text) {
                        run_line(to, draft.body.text).then(clear_line(draft))
                    } else {
                        // Carry what the person submitted. A host answering this press may
                        // have the conversation but no copy of this device's private draft.
                        send(
                                to,
                                body: draft.body,
                                reply_to: replying,
                                attachments: draft.files,
                                draft: .some(draft),
                            )
                            .then(set(replying, .none))
                    },
                    speakers: speakers(said),
                    attach: .some(file.choose(attach(draft))),
                    stop: stop,
                    ready: not draft.files.is_empty(),
                    format: format_ask,
                )
            }
        }
    }
}

/// A command was run from the conversation, leaving the draft ready for another.
action clear_line(d: Draft) (icon: .x, label: "Clear command") {
    d.body = RichText("")
}

/// Whether `text` reads as a tilolang call the person runs rather than says: one line, a dotted
/// name with no space in it before its first parenthesis, and a closing one at its end.
fn reads_as_call(text: Text) -> Bool {
    let line = text.trim()
    if line.contains("\n") or not line.ends_with(")") {
        return false
    }
    if let name = line.split("(").first() {
        name != "" and name.contains(".") and not name.contains(" ")
    } else { false }
}

/// The model the workspace's agents answer with, as a conversation with one offers it: every
/// model of every provider the person set up, the one in use marked, and what the answers here
/// have cost so far. Choosing one is the same change Settings' Agent models pane makes, and the
/// choice before it can be taken back.
view model_switcher(said: List<Message>) {
    let m = settings.agent_models
    ui.PopoverButton(
        if m.in_use.model_label != "" { m.in_use.model_label } else { std.say("Model") },
        icon: .sparkles,
        side: .above,
        trailing: true,
    ) {
        stack(gap: .tight) {
            ui.Text(std.say("Agents answer with"), role: .caption, secondary: true)
            for provider in m.providers.filter(p -> p.enabled) {
                ui.Text(provider.label, role: .label)
                for model in provider.models {
                    ui.ListRow(
                        model.label,
                        secondary: model.id,
                        selected: provider.id == m.in_use.provider and model.id == m.in_use.model,
                        icon: .sparkles,
                    ) {
                        on activate: settings.use_model(m, provider.id, model.id)
                    }
                }
            }
            if m.in_use.model != "" {
                let cost = answers_cost(said).round(4)
                ui.Text(std.say("Answers so far: ${cost}"), role: .caption, secondary: true)
                ui.Button(std.say("Undo the choice"), size: .small) {
                    on press: settings.undo_model(settings.agent_models)
                }
            }
        }
    }
}

/// A line the person ran from the composer, and what it answered: Running while it runs.
view line_run(l: host.LineRun) {
    stack(gap: .none) {
        ui.Text(l.line, role: .label, truncate)
        if l.running {
            ui.Text("Running…", role: .caption, secondary: true)
        } else if l.said != "" {
            ui.Text(l.said, role: .caption, secondary: not l.failed)
        }
    }
}

/// Who is typing here, from the system's presence: the lenses on `of` whose person is
/// composing a message in it (`l.composing`), never the person looking. A conversation with
/// no one typing says nothing, so the composer does not move.
view typing_here(of: TextChannel) {
    let typists = lenses(of).filter(l -> l.composing and not l.mine)
    if let first = typists.first() {
        let who = first.who.name() ?? phrase("tilolang-unnamed-member")
        ui.Text(
            if typists.len() == 1 {
                "{who} is typing…"
            } else { "{who} and others are typing…" },
            role: .caption,
            secondary: true,
        )
    }
}

/// [`typing_here`] for a direct conversation.
view direct_typing_here(of: Direct) {
    let typists = lenses(of).filter(l -> l.composing and not l.mine)
    if let first = typists.first() {
        let who = first.who.name() ?? phrase("tilolang-unnamed-member")
        ui.Text(
            if typists.len() == 1 {
                "{who} is typing…"
            } else { "{who} and others are typing…" },
            role: .caption,
            secondary: true,
        )
    }
}

/// [`typing_here`] for a thread.
view thread_typing_here(of: Thread) {
    let typists = lenses(of).filter(l -> l.composing and not l.mine)
    if let first = typists.first() {
        let who = first.who.name() ?? phrase("tilolang-unnamed-member")
        ui.Text(
            if typists.len() == 1 {
                "{who} is typing…"
            } else { "{who} and others are typing…" },
            role: .caption,
            secondary: true,
        )
    }
}

/// Edit, for whoever may edit the message (its author): puts the editor in its place.
view edit_button(m: Message, editing: State<Option<Message>>, revised: State<RichText>) {
    if created(m)?.owner == invoker and not m.body.is_empty() {
        ui.Button("Edit", icon: .pencil, icon_only: true) {
            on press: set(revised, m.body).then(set(editing, m))
        }
    }
}

/// Who wrote a message here: the person whose press or agent whose turn wrote it. None for one
/// carried in from another service: it shows the account that wrote it there (`persona`), not
/// whoever carried it, so it opens no run of the carrier's.
fn writer_of(m: Message) -> Option<Actor> {
    if m.by != "" or m.outside != .none { .none } else { created(m)?.who }
}

/// Who wrote a message where it came from, when it was carried here from another service, in
/// the place its author's face would stand: the account's own face and name, in the colour that
/// name draws, with where it wrote.
view persona(m: Message) {
    row(gap: .tight, align: .center) {
        ui.Avatar(name: m.by)
        ui.Text(m.by, role: .label)
        ui.Text("in {m.written_in}", role: .caption, secondary: true)
    }
}

/// What one message says: the message it answers, its text (or, while it is being edited, the
/// editor in its place), and the thread it started. `shown` is the transcript's own messages:
/// the list draws them where they stand, so what a message was made from reads once, as the
/// reference above it, and is left out of the links under it.
view message(
    m: Message,
    shown: List<Message>,
    editing: State<Option<Message>>,
    revised: State<RichText>,
) {
    // Whose card is open from a face among the reactions.
    state card: Option<Actor> = .none
    if let r = m.reply_to {
        std.quote(r)
    }
    std.origin(m)
    if let o = m.outside {
        row(gap: .tight, align: .center) {
            // A linked account is drawn as the member it belongs to, in their colour, wearing
            // the account's own picture when it has one.
            if let p = o.member {
                ui.Avatar(
                    who: p,
                    name: o.name,
                    picture: if o.avatar != "" { o.avatar } else { .none },
                )
            } else if o.avatar != "" {
                ui.Avatar(name: o.name, picture: o.avatar)
            }
            ui.Text("{o.name} wrote this in {o.service}", role: .caption, secondary: true)
        }
    } else if m.by != "" {
        persona(m)
    }
    if m.pinned {
        row(gap: .tight, align: .center) {
            ui.Icon(.pin, secondary: true)
            ui.Text("Pinned", role: .caption, secondary: true)
        }
    }
    reasoning(m)
    if let e = editing {
        if e == m {
            revision(m, speakers(shown), editing, revised)
        } else {
            said(m)
        }
    } else {
        said(m)
    }
    std.reach_note(m)
    if m.turn != "" {
        turn_steps(m)
    }
    attachments(m)
    if not m.outside_emoji.is_empty() {
        row(gap: .tight, align: .center) {
            for e in m.outside_emoji {
                ui.Avatar(name: ":{e.name}:", picture: e.picture, square: true)
            }
        }
    }
    if m.reacted != "" {
        ui.Text(m.reacted, role: .caption, secondary: true)
    }
    if not m.reactions.keys().is_empty() or not m.relayed_reactions.is_empty() {
        ui.Reactions(
            reactions: m.reactions,
            relayed: m.relayed_reactions.map(r -> "{r.emoji}\t{r.by}"),
        ) {
            on toggle(e): react(m, e)
            on person(who): set(card, who)
        }
        // Choosing a face among the reactions opens that person's card beside them, the card
        // their author's button opens.
        if let who = card {
            ui.Popover(
                label: "About {who.name() ?? phrase("tilolang-unnamed-member")}",
                open: true,
            ) {
                on dismiss: set(card, .none)
                person_card_of(who)
            }
        }
    }
    if let t = m.thread {
        std.thread_chip(t, count: t.messages.len(), last: t.messages.last(), archived: t.archived)
    }
    let listed = linked(m).filter(l -> shown.any(x -> l.of == x)).map(l -> l.of)
    std.linked(m, compact: true, without: listed)
}

/// Shared rendering for a message's attached files, images, videos, and host content-limit notes.
view attachments(m: Message) {
    if not m.attachments.is_empty() {
        stack(gap: .tight) {
            for f in m.attachments {
                if f.media.starts_with("image/") and refusal_of(f) == .none {
                    stack(gap: .tight) {
                        ui.Image(src: f.blob, alt: f.name, fit: .contain, max: 20rem)
                        ui.Chip(f.name, icon: .file_image) {
                            on press: open_attachment(f)
                        }
                    }
                }
            }
            row(gap: .tight, wrap: true) {
                for f in m.attachments {
                    if let _ = refusal_of(f) {
                        ui.Chip(f.name, icon: .triangle_alert, tone: .warning) {
                            on press: open_attachment(f)
                        }
                    } else if f.media.starts_with("video/") {
                        ui.Button("Replay {f.name}", icon: .play, size: .small) {
                            on press: open_attachment(f)
                        }
                    } else if not f.media.starts_with("image/") {
                        ui.Chip(f.name, icon: .paperclip) {
                            on press: open_attachment(f)
                        }
                    }
                }
            }
            for f in m.attachments {
                if let r = refusal_of(f) {
                    ui.StatusLine(
                        if r.limit == "file" {
                            "The host didn't keep {f.name}: it is larger than the {std.size(r.allowed, .mib)} it keeps of one file."
                        } else if r.limit == "member" {
                            "The host didn't keep {f.name}: this person's files take more than their {std.size(r.allowed, .mib)}."
                        } else if r.limit == "hourly" {
                            "The host didn't keep {f.name}: this person posted more than {std.size(r.allowed, .mib)} this hour."
                        } else if r.limit == "workspace" {
                            "The host didn't keep {f.name}: the workspace keeps more than {std.size(r.allowed, .mib)} on it."
                        } else {
                            "The host didn't keep {f.name}: it is more than the {std.size(r.allowed, .mib)} this host keeps."
                        },
                        status: .warning,
                    )
                    ui.Text(
                        if r.raise == "host" {
                            "The host's person can raise it in the server's settings."
                        } else {
                            "The workspace's owners can raise it in Settings, under Content limits."
                        },
                        role: .caption,
                        secondary: true,
                    )
                }
            }
        }
    }
}

view message_summary(m: Message) {
    let author = shown_name(m)
    ui.ListRow(
        title: if author != "" { author } else { meta(m).type_name },
        secondary: m.body.excerpt,
        icon: if m.turn != "" { .sparkles } else { .message_circle },
        dense: true,
    )
}

/// A step may report a resource before the turn does. Keep each result once,
/// including those only a step reported, in the order the turn presents them.
fn turn_results(t: host.Invoked, reply: Message) -> List<host.Resource> {
    let results: List<host.Resource> = []
    let steps = t.calls.flat_map(
        c -> match invoked(c) {
            .some(s) => s.made,
            .none => [],
        },
    )
    // An invocation can include its own reply among the resources it made.
    // The local Message and a published address name the same reply.
    let local = reply.id()
    let published = "tl:so.tilo.chat:{local}"
    for item in t.made + steps {
        if item.id() != local and item.id() != published and not results.contains(item) {
            results = results + [item]
        }
    }
    results
}

/// Leave room for the reply and its actions even after a batch of edits.
view result_rows(results: List<host.Resource>, t: host.Invoked) {
    let first = if results.count() > 3 { results.take(2) } else { results }
    for item in first {
        result_row(item, results, t)
    }
    if results.count() > first.count() {
        let remaining = results.count() - first.count()
        ui.DisclosureRow("{remaining} more results", dense: true) {
            for item in results.filter(r -> not first.contains(r)) {
                result_row(item, results, t)
            }
        }
    }
}

/// A result's reference is an address, not the resource's typed reading.
/// Open the original address even before its reading arrives.
view result_row(item: host.Resource, results: List<host.Resource>, t: host.Invoked) {
    state expanded: Bool = false
    let target = resource(item.id())
    let app_key = item.id().split(":").at(1) ?? ""
    let owner = device.apps.installed.find(a -> a.key == app_key)
    // Give a single unresolved result its step's name while its preview
    // loads. A shared step title cannot distinguish siblings in a batch.
    let detail = if target == .none and (owner == .none or results.count() == 1) {
        if let c = t.calls.find(c -> (invoked(c)?.made ?? []).contains(item)) {
            (invoked(c)?.title ?? "").trim()
        } else { "" }
    } else { "" }
    let named = results.count() == 1 and detail != ""
    let title = if let r = target {
        meta(r).title
    } else if named {
        detail
    } else {
        let name = if let a = owner { a.name } else { std.say("Result") }
        if results.count() > 1 {
            let number = (results.index_of(item) ?? 0) + 1
            "{name} {number}"
        } else { name }
    }
    let kind = if let r = target { meta(r).noun } else { "" }
    let preview: Option<host.Resource> = if let r = target {
        if meta(r).row { .some(r) } else { .none }
    } else { .none }
    let inline = if let r = preview { meta(r).opens } else { false }
    let opened = inline and expanded
    stack(gap: .none) {
        row(gap: .tight, align: .center) {
            stack(fill: 1.0) {
                // Keep the same address, drag handle and activation as the preview arrives.
                ui.DragSource(item.id(), title: title, opens_resource: true) {
                    on activate: session.open(item)
                    if opened {
                        ui.ListRow(
                            title,
                            secondary: "Open separately",
                            icon: .external_link,
                            dense: true,
                            wrap_title: true,
                        )
                    } else if let r = preview {
                        show(r, row: true)
                    } else if let a = owner {
                        ui.ListRow(title, value: kind, icon: a.icon, dense: true, wrap_title: true)
                    } else {
                        ui.ListRow(
                            title,
                            secondary: if named { "" } else { detail },
                            value: kind,
                            icon: .link,
                            dense: true,
                            wrap_title: true,
                        )
                    }
                }
            }
            if inline {
                ui.Button(
                    if opened { "Collapse {title}" } else { "Show {title} here" },
                    icon: if opened { .chevron_up } else { .chevron_down },
                    icon_only: true,
                    role: .plain,
                ) {
                    on press: set(expanded, not expanded)
                }
            }
        }
        // Keep the editor outside the draggable link so text selection stays local.
        if opened {
            if let r = preview {
                stack(height: (space.height * space.rem * 0.54).min(400.0).max(200.0) * 1dp) {
                    show(r, fill)
                }
            }
        }
    }
}

/// The agent's turn a reply is, as the invocation that wrote it stands on the system's dispatch:
/// each step it took, what it asks the person, and what its model calls cost. Stop while it runs,
/// which cancels the invocation; Retry once it ended, which runs it again into this message.
view turn_steps(m: Message) {
    if let t = invoked(m.turn) {
        let active = t.state == "running" or t.state == "waiting"
        let show = not t.calls.is_empty()
            or t.failure != ""
            or t.state == "failed"
            or t.state == "cancelled"
            or active and not m.body.is_empty()
        if show {
            ui.DisclosureRow(
                turn_said(t),
                dense: true,
                expanded: if active or t.state == "failed" { .some(true) } else { .none },
            ) {
                trailing: {
                    turn_control(t)
                }
                for c in t.calls {
                    if let s = invoked(c) {
                        turn_step(c, s, false)
                    }
                }
                if t.failure != "" and not t.calls.any(c -> invoked(c)?.failure == .some(t.failure)) {
                    ui.Text(human_failure(t.failure), role: .caption)
                }
            }
        }
        result_rows(turn_results(t, m), t)
    }
}

/// Actions on a turn need visible names even when the host supplies no icon.
view turn_control(t: host.Invoked) {
    if t.state == "running" or t.state == "waiting" {
        ui.Button("Stop", icon: .square, size: .small, role: .plain) {
            on press: host.cancel(t.record)
        }
    } else if t.state == "ended" or t.state == "failed" or t.state == "cancelled" {
        ui.Button("Try again", icon: .refresh, size: .small, role: .plain) {
            on press: host.retry(t.record)
        }
    }
}

/// How a turn stands in a line: what it is doing, the model it asked and what it cost.
fn turn_said(t: host.Invoked) -> Text {
    let state = if t.state == "running" {
        "Working…"
    } else if t.state == "waiting" {
        "Waiting for your answer"
    } else if t.state == "failed" {
        "Failed"
    } else if t.state == "cancelled" { "Stopped" } else { "Done" }
    let model = if t.model != "" { " · {t.provider}/{t.model}" } else { "" }
    let cost = if t.cost > 0.0 { " · ${t.cost.round(4)}" } else { "" }
    "{state}{model}{cost}"
}

/// Shared approval UI for a waiting step across Chat and Assistant: shows the reason, target, and
/// labelled facts/destination from the host's `Asked` record before approval, derives visible
/// decisions strictly from `a.offers` (never offering Always unless the host offers
/// `approve_and_grant` with verb/plural on a non-destructive action), and never offers a blind
/// Allow before the matching asked record arrives.
view step_approval(call_id: Text, s: host.Invoked) {
    let waiting = query(invocations.Invocation, status: .waiting).find(q -> q.id == call_id)
    if let a = waiting?.asked {
        let labelled = a.facts.filter(f -> f.label != "")
        let lines = a.facts.filter(f -> f.label == "")
        let yes = if a.name != "" {
            a.name
        } else if a.verb != "" { a.verb } else { std.say("Allow") }
        let can_always = a.offers.contains(.approve_and_grant)
            and a.verb != ""
            and a.plural != .none
            and not a.destructive
        ui.Card(title: "Approval needed", icon: .hand) {
            if a.words != "" {
                ui.Text(a.words, role: .subheading)
            }
            if let on = a.on {
                ui.Text(on)
            }
            for f in lines {
                ui.Text(f.value, secondary: true)
            }
            if not labelled.is_empty() {
                ui.PropertyList {
                    for f in labelled {
                        ui.Property(f.label, f.value)
                    }
                }
            }
            std.action_effects(a.effects, writer: e -> e.app, what: e -> e.what)
            if a.destructive {
                ui.Text("Undo can't bring this back", secondary: true)
            }
            row(gap: .tight, wrap: true) {
                if a.offers.contains(.approve) {
                    ui.Button(
                        yes,
                        icon: .check,
                        role: if a.destructive { .destructive } else { .primary },
                        size: .small,
                    ) {
                        on press: host.resolve(s.record, "approve")
                    }
                }
                if a.offers.contains(.decline) {
                    ui.Button(a.decline ?? std.say("Deny"), icon: .x, size: .small) {
                        on press: host.resolve(s.record, "decline")
                    }
                }
            }
            if can_always {
                let asker = a.by.agent?.name ?? a.by.app?.title ?? ""
                row(gap: .tight, align: .center, wrap: true) {
                    ui.Button("Always", size: .small, role: .plain) {
                        on press: host.resolve(s.record, "approve_and_grant")
                    }
                    ui.Text(
                        if asker == "" {
                            "{a.verb} {a.plural ?? ""}"
                        } else { "{asker} · {a.verb} {a.plural ?? ""}" },
                        role: .caption,
                        secondary: true,
                    )
                }
            }
        }
    } else {
        pending_status("Waiting for approval details…")
    }
}

/// Keep the status visible alongside its indicator while a reply is pending.
view pending_status(status: Text) {
    row(gap: .tight, align: .center) {
        ui.Spinner(label: status, beside: .caption)
        ui.Text(status, role: .caption, secondary: true)
    }
}

/// Keep the step's name and its controls together. Only technical output folds away.
view turn_step(call_id: Text, s: host.Invoked, turn_undoable: Bool) {
    let place = acted_in(s)
    let title = step_said(s, place)
    let details = s.output != "" or s.action != "" or s.undoable and turn_undoable
    stack(gap: .tight) {
        if details and s.state != "running" {
            ui.DisclosureRow(
                title,
                dense: true,
                icon: if s.state == "failed" {
                    .triangle_alert
                } else if s.state == "waiting" {
                    .hand
                } else if s.state == "cancelled" { .circle_x } else { .circle_check },
            ) {
                trailing: {
                    step_controls(s, place, turn_undoable)
                }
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
        } else {
            row(gap: .tight, align: .center) {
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
                    )
                }
                ui.Text(title, role: .caption, fill: 1.0)
                step_controls(s, place, turn_undoable)
            }
        }
        if s.state == "waiting" {
            step_approval(call_id, s)
        }
        if s.failure != "" {
            ui.Text(human_failure(s.failure), role: .caption)
        }
    }
}

view step_controls(s: host.Invoked, place: Option<device.App>, turn_undoable: Bool) {
    row(gap: .tight, align: .center, wrap: true) {
        if s.duration_ms > 0 {
            ui.Text(format_duration(s.duration_ms), role: .caption, secondary: true)
        }
        if s.made.is_empty() {
            if let a = place {
                ui.Chip(a.name, icon: a.icon) {
                    on press: session.open_app(app: a.key)
                }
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

/// What a step did, in a line: what it was called, else what its change did, else the app and
/// humanized verb it acted on.
fn step_said(s: host.Invoked, place: Option<device.App>) -> Text {
    if s.title != "" {
        s.title
    } else if s.summary != "" {
        s.summary
    } else {
        let parts = s.action.split("#")
        let verb = if parts.len() > 1 {
            (parts.at(1) ?? "").replace("_", " ").replace("-", " ").trim()
        } else { "" }
        if let a = place {
            if verb != "" { "{a.name} · {verb}" } else { "Used {a.name}" }
        } else if verb != "" { verb } else { "A step" }
    }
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

/// A turn the person asked on the canvas, standing where they asked: the agent's answer, under
/// the person's message it answers as a quiet line, with the turn's steps and controls. The
/// conversation it is in opens from its place's handle.
view turn(m: Message) {
    stack(gap: .tight) {
        if let r = m.reply_to {
            text(r.body.excerpt, secondary: true)
        }
        reasoning(m)
        said(m)
        if m.turn != "" {
            turn_steps(m)
        }
    }
}

/// What the agent's model reasoned toward an answer: live and expanded with a spinner while
/// actively reasoning, then automatically folded into one quiet line once the answer streams in.
/// While a reply has begun before its first token arrives, shows a calm inline thinking state.
view reasoning(m: Message) {
    let active_turn: Option<host.Invoked> = if m.turn != "" {
        if let t = invoked(m.turn) {
            if t.state == "running" or t.state == "waiting" { .some(t) } else { .none }
        } else { .none }
    } else { .none }
    if m.reasoning != "" {
        let reasoning_now = active_turn != .none and m.body.is_empty()
        ui.DisclosureRow(
            if reasoning_now { std.say("Reasoning…") } else { std.say("Reasoning") },
            dense: true,
            expanded: if reasoning_now { .some(true) } else { .none },
        ) {
            trailing: {
                if reasoning_now {
                    ui.Spinner(label: "", beside: .caption)
                }
            }
            ui.Text(m.reasoning, role: .caption, secondary: true)
        }
    } else if let t = active_turn {
        if m.body.is_empty() and m.sent_view == "" and t.calls.is_empty() {
            if t.state == "waiting" {
                row(gap: .tight, align: .center) {
                    ui.Icon(.hand, size: .small, tone: .warning)
                    ui.Text("Waiting for your answer", role: .caption, secondary: true)
                }
            } else {
                thinking()
            }
        }
    }
}

/// Keep the timer with the message that is waiting for its first token.
view thinking() {
    state seconds: Int = 0
    every 1s: set(seconds, seconds + 1)
    row(gap: .tight, align: .center) {
        pending_status(std.say("Thinking…"))
        if seconds >= 2 {
            ui.Text(format_duration(seconds * 1000), role: .caption, secondary: true, numeric: true)
        }
    }
}

/// What a message says, and that it was edited when its history holds an edit.
view said(m: Message) {
    if let s = m.live_share {
        live_share(m, s)
    } else if m.sent_view != "" and not m.body.is_empty() {
        ui.Text(m.body.text, role: .subheading)
    } else if not m.body.is_empty() {
        // Agent replies and pasted markdown arrive as unstyled plain text in `m.body`.
        // Parse them as Markdown unless the body already carries rich runs, mentions, or media.
        let unstyled_plain = m.body.references.is_empty()
            and m.body.people.is_empty()
            and m.body.images.is_empty()
            and m.body.markdown == m.body.text
        if unstyled_plain {
            rich_text(RichText.from_markdown(m.body.text))
        } else {
            rich_text(m.body)
        }
    }
    for p in m.parts {
        rich_text(RichText.from_markdown(p.body))
    }
    if m.sent_view != "" {
        sent_view_card(m)
    }
    if history(m).any(v -> v.is(edit)) {
        edit_history(m)
    }
}

/// A live generated view carried by a message, with Save to Views, Edit, and Open beside controls.
/// Reuses the saved `WrittenView` reference once saved so subsequent Edit/Open beside presses never
/// create duplicate views, targets that exact saved view resource, and surfaces any denial visibly
/// without navigating.
view sent_view_card(m: Message) {
    state editing_view: Bool = false
    state view_title: Text = ""
    state view_source: Text = ""
    // A save or denial describes one revision. An agent can rewrite the
    // view in place while its reader is still looking at this message.
    state result: Text = ""
    state saved_source: Text = ""
    let current = if saved_source == m.sent_view { result } else { "" }
    let existing_saved = view_result_id(current)
    let error = view_result_error(current)
    let mine = created(m)?.owner == invoker
    let compact = space.compact
    stack(gap: .tight) {
        if let made = created(m) {
            embed(m.sent_view, author: made.who, invocation: .none)
        }
        if editing_view and mine {
            ui.Card(title: "Edit view") {
                stack(gap: .related) {
                    ui.TextInput(bind: view_title, placeholder: "View title")
                    ui.CodeEditor(
                        bind: view_source,
                        language: .plain_text,
                        placeholder: "view my_view() \{ ... \}",
                        min_lines: 6,
                        max_lines: 16,
                        gutter: true,
                    )
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Button("Save changes", icon: .check, role: .primary, size: .small) {
                            on press: rewrite_view(m, title: view_title, definition: view_source)
                                .then(set(editing_view, false))
                        }
                        ui.Button(
                            "Copy source",
                            icon: .copy,
                            icon_only: compact,
                            role: .plain,
                            size: .small,
                        ) {
                            on press: copy_view_source(m)
                        }
                        ui.Button("Cancel", role: .plain, size: .small) {
                            on press: set(editing_view, false)
                        }
                    }
                }
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            if existing_saved == "" {
                ui.Button(
                    "Save to Views",
                    icon: .bookmark,
                    role: .secondary,
                    size: .small,
                    icon_only: space.width * space.rem < 250.0,
                ) {
                    on press: {
                        let res = save_view(m)
                        set(result, res).then(set(saved_source, m.sent_view))
                    }
                }
            } else {
                row(gap: .tight, align: .center) {
                    ui.Icon(.check, size: .small, secondary: true)
                    ui.Text("Saved to Views", role: .caption, secondary: true)
                }
            }
            if mine {
                ui.Button(
                    if editing_view { "Close editor" } else { "Edit" },
                    icon: if editing_view { .x } else { .code },
                    icon_only: compact,
                    role: .plain,
                    size: .small,
                ) {
                    on press: set(view_title, m.body.excerpt)
                        .then(set(view_source, m.sent_view))
                        .then(set(editing_view, not editing_view))
                }
            } else {
                ui.Button("Edit", icon: .code, icon_only: compact, role: .plain, size: .small) {
                    on press: {
                        let res = save_and_open_view(m, existing: existing_saved, beside: false)
                        set(result, res).then(set(saved_source, m.sent_view))
                    }
                }
            }
            ui.Button(
                "Open beside",
                icon: .panel_right,
                icon_only: compact,
                role: .plain,
                size: .small,
            ) {
                on press: {
                    let res = save_and_open_view(m, existing: existing_saved, beside: true)
                    set(result, res).then(set(saved_source, m.sent_view))
                }
            }
        }
        if error != "" {
            ui.StatusLine(error, status: .warning)
        }
    }
}

/// A window shared live into the conversation: the window itself, as the shell pictures it live,
/// under its title, its app and what the others may do there. The sharer switches that and stops
/// the share here; a share that ended says so in the window's place. The window stands as this
/// device's shell holds it: the sharer's own window, or the place another member's share shows in.
view live_share(m: Message, s: LiveShare) {
    let mine = created(m)?.owner == invoker
    let held = device.shares.sharing.find(x -> x.tab == s.window)
    let watched = device.shares.watching.find(x -> x.tab == s.window)
    // The sharer's own device knows the share ended when the shell no longer shares the window,
    // however it was stopped: from here, from the window's bar, or by closing it.
    let here = device.windows.all.any(w -> w.key == s.window and not w.elsewhere)
    let ended = s.ended or here and held == .none
    let can_edit = if let h = held { h.input_allowed } else { s.can_edit }
    ui.Card {
        stack(gap: .tight) {
            row(gap: .tight, align: .center) {
                ui.Icon(.screen_share, secondary: true)
                ui.Text(
                    if s.title != "" { s.title } else { s.app_name },
                    role: .label,
                    lines: 1,
                    truncate,
                    fill,
                )
                if ended {
                    ui.Badge("No longer shared", tone: .neutral)
                } else {
                    ui.Badge("Live", tone: .info)
                }
            }
            if ended {
                ui.Text(
                    if s.app_name != "" {
                        "{s.app_name} is no longer shared"
                    } else { "No longer shared" },
                    role: .caption,
                    secondary: true,
                )
            } else {
                layers(aspect: 1.6) {
                    if let h = held {
                        ui.WindowPreview(s.window)
                    } else if let w = watched {
                        ui.WindowPreview(w.shown_in)
                    }
                    if held == .none and watched == .none {
                        row(fill, align: .center, distribute: .center) {
                            ui.Button("Show it live", icon: .eye) {
                                on press: device.watch(
                                    device.shares,
                                    tab: s.window,
                                    workspace: s.workspace,
                                )
                            }
                        }
                    }
                }
                row(gap: .tight, align: .center) {
                    ui.Text(
                        if s.app_name != "" {
                            "{s.app_name} · {if can_edit { "Can edit" } else { "View only" }}"
                        } else if can_edit { "Can edit" } else { "View only" },
                        role: .caption,
                        secondary: true,
                        fill,
                    )
                    if mine {
                        ui.ToggleGroup(caption: "What others may do") {
                            ui.Segment("View only", chosen: not can_edit) {
                                on press: set_share_access(m, can_edit: false)
                            }
                            ui.Segment("Can edit", chosen: can_edit) {
                                on press: set_share_access(m, can_edit: true)
                            }
                        }
                        ui.Button("Stop sharing", icon: .eye_off, role: .destructive) {
                            on press: stop_sharing(m)
                        }
                    }
                }
            }
        }
    }
}

/// The windows of this device a person may share into `to`, each through the shell's own share,
/// the one they used last first.
view share_menu(
    to: TextChannel | Thread | Direct,
    compact: Bool,
    asked: State<Int>,
    format_ask: State<Option<Text>>,
) {
    let mine = device.windows.all.filter(w -> not w.elsewhere).sort_by(w -> w.recency)
    ui.MenuButton(
        if compact { "Message tools" } else { "Share a window" },
        icon: if compact { .ellipsis } else { .screen_share },
        icon_only: true,
        role: .plain,
    ) {
        if compact {
            ui.MenuItem("Bold", icon: .bold, group: "Format") {
                on choose: set(asked, asked + 1).then(set(format_ask, "bold:{asked + 1}"))
            }
            ui.MenuItem("Italic", icon: .italic, group: "Format") {
                on choose: set(asked, asked + 1).then(set(format_ask, "italic:{asked + 1}"))
            }
            ui.MenuItem("Inline code", icon: .code, group: "Format") {
                on choose: set(asked, asked + 1).then(set(format_ask, "code:{asked + 1}"))
            }
            ui.MenuItem("Code block", icon: .file_code, group: "Format") {
                on choose: set(asked, asked + 1).then(set(format_ask, "fence:{asked + 1}"))
            }
            ui.MenuItem("Quote", icon: .quote, group: "Format") {
                on choose: set(asked, asked + 1).then(set(format_ask, "quote:{asked + 1}"))
            }
        }
        if mine.is_empty() {
            ui.MenuItem(
                "Open the window you want to share, then come back here.",
                disabled: true,
                group: if compact { "Share a window" },
            )
        }
        for w in mine {
            ui.MenuItem(
                std.say("Share {w.title}"),
                icon: .app_window,
                group: if compact { "Share a window" },
            ) {
                on choose: share_window(to, window: w.key)
            }
        }
    }
}

/// What a message said before it was edited: one quiet line, which opens each version it had
/// with who changed it and when, so what it said before is read without leaving the
/// conversation. The words above are the message as it stands.
view edit_history(m: Message) {
    let from_agent = m.turn != ""
        or if let made = created(m) { made.who.kind() == .agent } else { false }
    if not from_agent {
        ui.DisclosureRow(std.say("Edited"), dense: true) {
            for v in history(m).filter(v -> v.is(edit)) {
                for c in v.changes.filter(c -> c.field == "body") {
                    stack(gap: .tight) {
                        ui.Text("{v.actor} · {v.at}", role: .caption, secondary: true)
                        c.before
                    }
                }
            }
        }
    }
}

/// A message being edited in place: its text in an editor, saved or left as it was.
view revision(
    m: Message,
    participants: List<Actor>,
    editing: State<Option<Message>>,
    revised: State<RichText>,
) {
    let cancel = set(editing, .none)
    let save = edit(m, revised).then(cancel)
    stack(gap: .tight) {
        rich_input(
            bind: revised,
            placeholder: "Edit message",
            speakers: participants,
            autofocus: true,
        ) {
            on submit: if revised.is_empty() { set(revised, RichText("")) } else { save }
            on cancel: cancel
        }
        row(gap: .related, align: .center, distribute: .end) {
            ui.Button("Cancel", role: .plain) {
                on press: cancel
            }
            ui.Button(
                "Save",
                icon: .check,
                role: .primary,
                enabled: not revised.is_empty(),
                description: if revised.is_empty() { "Type a message first" } else { "" },
            ) {
                on press: save
            }
        }
    }
}
