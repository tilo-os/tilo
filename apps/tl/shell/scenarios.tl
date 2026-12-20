// What the shell's scenarios stage with: the workspace, strips and places, the people, the
// windows, the notices and the live sessions a scenario fills a layout from. Each scenario is a
// file of its own beside this one (`*.scenario.tl`, which tools/layout-check/scenarios.py lists),
// so a run of one reads that and none of the others. None of it is a person's: a real first
// launch starts empty.
use so.tilo.chat as chat
use so.tilo.notes as notes
use so.tilo.tasks as tasks

/// What is live now, as the session publishes it: music this computer plays, and a video Tube
/// plays on the person's phone.
fn playing_here_and_on_the_phone() -> device.Live {
    device.Live(
        rows: [
            device.LiveItem(
                key: "tl:so.tilo.tube:v-magnet",
                resource: "tl:so.tilo.tube:v-magnet",
                app: "so.tilo.tube",
                source: "Tube",
                here: false,
                device: "Ada's phone",
                since: "2026-11-23T16:20:00Z",
            ),
            device.LiveItem(
                key: "player",
                source: "Music",
                here: true,
                title: "Clair de lune",
                subtitle: "Claude Debussy",
                icon: "music",
                playing: true,
                controls: [
                    device.LiveControl(
                        id: "previous",
                        label: "Previous",
                        icon: "skip-back",
                        transport: "previous",
                    ),
                    device.LiveControl(
                        id: "play-pause",
                        label: "Pause",
                        icon: "pause",
                        transport: "play-pause",
                    ),
                    device.LiveControl(
                        id: "next",
                        label: "Next",
                        icon: "skip-forward",
                        transport: "next",
                    ),
                ],
            ),
        ],
    )
}

/// Adds a workspace, with one row, to `a`, and returns the row's key.
action a_workspace(a: Layout, name: Text) -> Text {
    let w = a.workspaces.insert(LayoutWorkspace(key: "w-{name}", name: name))
    let r = a.rows.insert(
        LayoutRow(key: "r-{name}", workspace: w.key, name: name, shell: "so.tilo.shell.strips"),
    )
    r.key
}

/// Adds the workspace in front, with its row in front, to `a`, and returns the row's key.
action a_front_workspace(a: Layout, name: Text) -> Text {
    let w = a.workspaces.insert(LayoutWorkspace(key: "w-{name}", name: name, current: true))
    let r = a.rows.insert(
        LayoutRow(
            key: "r-{name}",
            workspace: w.key,
            name: name,
            shell: "so.tilo.shell.strips",
            current: true,
        ),
    )
    r.key
}

/// Adds a strip named `name` to `row` at `width`, and returns its key.
action a_strip(a: Layout, row: Text, name: Text, width: Int) -> Text {
    let s = a.strips.insert(
        LayoutStrip(
            key: "s-{row}-{name}",
            workspace: "w-Main",
            row: row,
            width: width,
            shell: "so.tilo.shell.strips",
        ),
    )
    s.key
}

/// Adds a strip named `name` to `row` at `width`, shown on `display`, and returns its key.
action a_strip_on(a: Layout, row: Text, name: Text, width: Int, display: Int) -> Text {
    let s = a.strips.insert(
        LayoutStrip(
            key: "s-{row}-{name}",
            workspace: "w-Main",
            row: row,
            width: width,
            display: display,
            shell: "so.tilo.shell.strips",
        ),
    )
    s.key
}

/// Adds a place showing the note at `index` of the notebook to `strip`, and returns its key.
action a_note_place(a: Layout, strip: Text, index: Int) -> Text {
    let chosen = notes.notebook.notes.take(index + 1)
    if let n = chosen.last() {
        let p = a.places.insert(
            LayoutPlace(
                key: "p-{index}",
                strip: strip,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        return p.key
    }
    ""
}

/// A place of a kind this build has no document for: it stands as it is, which is what a place
/// another shell made looks like.
action a_foreign_place(a: Layout, strip: Text, index: Int, title: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: "f-{index}",
            strip: strip,
            shows: "so.tilo.terminal",
            title: title,
            name: "{title} — Terminal",
            shell: "so.tilo.shell.other",
        ),
    )
    p.key
}

/// A place showing a search for `text` under the key `key`, with the two matches the notes app
/// answered: the shell's own page, so a tab of such places swaps only the shell's content.
action a_query_place_at(a: Layout, strip: Text, key: Text, text: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: key,
            strip: strip,
            title: "Search: {text}",
            name: "Search: {text}",
            shell: "so.tilo.shell.strips",
        ),
    )
    a.queries.insert(
        LayoutQuery(
            key: p.key,
            text: text,
            in_app: "so.tilo.notes",
            kind: "notes.note",
            state: "several",
        ),
    )
    let i = 0
    for n in notes.notebook.notes.take(2) {
        a.refs.insert(
            LayoutRef(
                key: "m-{key}-{i}",
                query: p.key,
                address: n.id(),
                title: n.title,
                kind: "notes.note",
            ),
        )
        i += 1
    }
    p.key
}

/// Adds a place showing a search for `text` to `strip`, with the two matches the notes app
/// answered, and returns the place's key: the state a place stands in until the person chooses
/// one of the resources it found (shell.md §8).
action a_query_place(a: Layout, strip: Text, text: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: "q-{strip}",
            strip: strip,
            title: "Search: {text}",
            name: "Search: {text}",
            shell: "so.tilo.shell.strips",
        ),
    )
    a.queries.insert(
        LayoutQuery(
            key: p.key,
            text: text,
            in_app: "so.tilo.notes",
            kind: "notes.note",
            state: "several",
        ),
    )
    for n in notes.notebook.notes.take(2) {
        a.refs.insert(
            LayoutRef(
                key: "m-{n.title}",
                query: p.key,
                address: n.id(),
                title: n.title,
                kind: "notes.note",
            ),
        )
    }
    p.key
}

/// The applications installed on this device, as the launcher lists them: the ones the shell's
/// shots and its layouts show.
fn installed_apps() -> List<device.App> {
    return [
        device.App(key: "so.tilo.notes", name: "Notes", icon: "notebook", category: "work"),
        device.App(key: "so.tilo.chat", name: "Chat", icon: "message-square", category: "work"),
        device.App(key: "so.tilo.tasks", name: "Tasks", icon: "list-checks", category: "work"),
        device.App(key: "so.tilo.settings", name: "Settings", icon: "settings", category: "system"),
    ]
}

/// The agent models Settings publishes (`settings.agent_models`): two providers a person let agents
/// use, and the model they answer with. A scenario that shows the canvas' composer stages it, so the
/// model the composer switches stands beside the line the person types on.
fn agent_models() -> settings.AgentModels {
    return settings.AgentModels(
        providers: [
            settings.AgentProviderShown(
                id: "anthropic",
                label: "Anthropic",
                enabled: true,
                models: [
                    settings.AgentModelShown(id: "claude", label: "Claude"),
                    settings.AgentModelShown(id: "claude-haiku", label: "Claude Haiku"),
                ],
                model: "claude",
                model_label: "Claude",
            ),
            settings.AgentProviderShown(
                id: "local",
                label: "On this device",
                enabled: true,
                models: [settings.AgentModelShown(id: "small", label: "Small")],
                model: "small",
                model_label: "Small",
            ),
        ],
        in_use: settings.AgentModelInUse(
            provider: "anthropic",
            model: "claude",
            model_label: "Claude",
        ),
    )
}

/// The styles the shell's own build ships, as a device with it installed lists them, and the one
/// the person's record names as what they show (`installed.current`): the session reads that
/// choice from the record and publishes it, and a staged window has no session, so a scenario
/// that shows a style other than the built-in strips stages this reading itself.
fn shell_styles(current: Text) -> styles.Styles {
    return styles.Styles(
        offered: [
            styles.Style(
                style: "so.tilo.shell:strips",
                package: "so.tilo.shell",
                name: "strips",
                line: "Strips",
                loads: true,
                reason: "",
            ),
            styles.Style(
                style: "so.tilo.shell:frames",
                package: "so.tilo.shell",
                name: "frames",
                line: "Frames",
                loads: true,
                reason: "",
            ),
            styles.Style(
                style: "so.tilo.shell:frameless",
                package: "so.tilo.shell",
                name: "frameless",
                line: "Frameless",
                loads: true,
                reason: "",
            ),
            styles.Style(
                style: "so.tilo.shell:desktop",
                package: "so.tilo.shell",
                name: "desktop",
                line: "Desktop",
                loads: true,
                reason: "",
            ),
        ],
        current: current,
    )
}

/// A shell of one note in the style named, with that place in front, and the style's own settings
/// open over it: what a person sees who opens them from the bar's style menu.
action a_style_settings(style: Text) -> Layout {
    let v = viewing
    v.style = style
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 667)
    a_note_place(a, one, 0)
    a.front = one
    let sh = root Shell
    sh.settings_open = true
    a
}

/// The traditional desktop: the preset furthest from the strips and the canvas, staged with
/// real documents. Three windows stand where the person left them over the shell — a note, the
/// note beside it and a chat channel — the note in front over the corners of the other two as a
/// person working leaves them, each still named by its own bar; the in-front place's own resource publishes the commands the top bar's
/// action strip draws (the notes app's `group:` runs), and the dock rides the foot. The style
/// is the desktop and the chrome preset the traditional one, so this is exactly what a
/// person sees when they pick it.
/// The windows a person leaves open on a working desktop: a note, the note beside it, and a chat
/// channel, each on the strip the chrome's own style gave them. A dock shows the apps that run
/// here beside the ones the person pinned, so a scenario that stages a dock stages this too.
fn desktop_windows() -> device.Windows {
    device.Windows(
        all: [
            device.Window(
                key: "p1",
                title: layout.places.find(p -> p.key == "p1")?.title ?? "Release planning",
                origin_app: "Notes",
                app_key: "so.tilo.notes",
                icon: "notebook",
                strip: "Main",
                workspace: "Studio",
                recency: 1,
                focused: true,
                preview: "live",
            ),
            device.Window(
                key: "p2",
                title: layout.places.find(p -> p.key == "p2")?.title ?? "Launch checklist",
                origin_app: "Notes",
                app_key: "so.tilo.notes",
                icon: "notebook",
                strip: "Main",
                workspace: "Studio",
                recency: 3,
                focused: false,
                preview: "live",
            ),
            device.Window(
                key: "p3",
                title: layout.places.find(p -> p.key == "p3")?.title ?? "design",
                origin_app: "Chat",
                app_key: "so.tilo.chat",
                icon: "message-square",
                strip: "Main",
                workspace: "Studio",
                recency: 2,
                focused: false,
                preview: "live",
            ),
        ],
    )
}

/// The same places the two desktop presets lay out, in the session's window order.
fn writing_windows() -> device.Windows {
    device.Windows(
        all: [
            device.Window(
                key: "p-0",
                title: "Q3 plan",
                origin_app: "Notes",
                app_key: "so.tilo.notes",
                icon: "notebook",
                strip: "Writing",
                workspace: "Main",
                recency: 1,
                focused: true,
                preview: "live",
            ),
            device.Window(
                key: "tasks",
                title: "Tasks",
                origin_app: "Tasks",
                app_key: "so.tilo.tasks",
                icon: "list-checks",
                strip: "Tasks",
                workspace: "Main",
                recency: 2,
                focused: false,
                preview: "live",
            ),
        ],
    )
}

/// The people here, as the roster stages them, with someone just arrived: the bar says so beside
/// the faces for a moment.
fn people_here() -> device.People {
    return device.People(rows: people_rows(), me: me_here(), arrived: ["Mia Clayton"])
}

/// Everyone here: two people working, one away, one following this person, and software working
/// in a window.
fn people_rows() -> List<device.Person> {
    return [
        device.Person(
            key: "mia",
            name: "Mia Clayton",
            colour: "ed914c",
            agent: false,
            me: false,
            availability: "available",
            doing: "Rewriting the launch note",
            automatic: true,
            activity: "Release planning",
            in_app: "Notes",
            call: "",
            following: false,
            follower: true,
        ),
        device.Person(
            key: "sam",
            name: "Sam Okafor",
            colour: "3f9ae0",
            agent: false,
            me: false,
            availability: "away",
            doing: "",
            activity: "",
            in_app: "Tasks",
            call: "c_voice\nvoice",
            following: false,
            follower: false,
        ),
        device.Person(
            key: "fieldwork",
            name: "Fieldwork",
            colour: "7c8cf8",
            agent: true,
            me: false,
            availability: "available",
            doing: "",
            activity: "Launch checklist",
            in_app: "Tasks",
            call: "",
            following: false,
            follower: false,
        ),
    ]
}

/// The person at this device, as their own card shows them.
fn me_here() -> device.Person {
    return device.Person(
        key: "self",
        name: "Ada Lovelace",
        colour: "f7857d",
        agent: false,
        me: true,
        availability: "available",
        doing: "Shipping the shell",
        activity: "",
        in_app: "",
        call: "",
        following: false,
        follower: false,
    )
}

/// The text channel named `name` in the chat's sidebar, on its own or in a category.
fn channel_named(name: Text) -> Option<chat.TextChannel> {
    for x in chat.conversations.channels {
        match x {
            c: chat.Category => {
                for y in c.channels {
                    match y {
                        t: chat.TextChannel => {
                            if t.name == name {
                                return t
                            }
                        }
                        v: chat.VoiceChannel => {}
                    }
                }
            }
            t: chat.TextChannel => {
                if t.name == name {
                    return t
                }
            }
            v: chat.VoiceChannel => {}
            d: chat.Direct => {}
        }
    }
    .none
}

/// A notice: a board moved on.
fn release_moved() -> device.Notice {
    return device.Notice(
        number: 3,
        title: "Release 4.2 moved to Review",
        body: "Jo moved the board on.",
        from: "Tasks",
        kind: "info",
        seen: true,
    )
}

/// A notice: Mia asking about the launch date.
fn mia_mention() -> device.Notice {
    return device.Notice(
        number: 1,
        title: "Mia mentioned you in Release planning",
        body: "Can you check the launch date?",
        from: "Notes",
        kind: "info",
        seen: false,
        actions: [
            device.NoticeAction(key: "open", label: "Reply"),
            device.NoticeAction(key: "later", label: "Later"),
        ],
    )
}

/// A notice: Fieldwork done filing.
fn threads_filed() -> device.Notice {
    return device.Notice(
        number: 2,
        title: "Three threads filed",
        body: "Fieldwork filed 3 threads into Receipts.",
        from: "Fieldwork",
        kind: "success",
        seen: false,
    )
}

/// A notice: a failed build.
fn build_failed() -> device.Notice {
    return device.Notice(
        number: 4,
        title: "Build failed",
        body: "The link check found 4 broken links.",
        preview: true,
        from: "Forgejo",
        kind: "error",
        seen: false,
        actions: [
            device.NoticeAction(key: "open", label: "Open the run"),
            device.NoticeAction(key: "retry", label: "Retry"),
        ],
    )
}

/// A notice: a notebook shared.
fn notebook_shared() -> device.Notice {
    return device.Notice(
        number: 5,
        title: "Ada shared a notebook",
        body: "Launch checklist is now yours to edit.",
        from: "Chat",
        kind: "info",
        seen: true,
    )
}

/// A notice: a backup done.
fn backup_done() -> device.Notice {
    return device.Notice(
        number: 6,
        title: "Backup finished",
        body: "Your laptop backed up 12 GB of changes.",
        from: "Settings",
        kind: "success",
        seen: true,
    )
}

/// A call that waits for the person `waiting_for`, as the workspace's invocations list it: its
/// asked record `record` of `asked_in`, the action `name`, who asks, since when, and what the
/// card shows of it. Always is offered where it names what it lets the asker do.
fn waiting_record(
    asked_in: Text,
    record: Text,
    name: Text,
    by: invocations.Asker,
    asked_at_ms: Int,
    words: Text,
    on: Option<Text>,
    facts: List<invocations.Fact>,
    choices: List<Text>,
    destructive: Bool,
    verb: Text,
    plural: Option<Text>,
    pressed: Option<invocations.Pressed>,
    conversation: Option<Text>,
    waiting_for: Actor,
    form: List<invocations.FormField>,
    effects: List<invocations.DeclaredEffect>,
    effect: Option<invocations.Effect>,
    files: Option<invocations.FilesAsked>,
) -> invocations.Invocation {
    let names = asked_in == "home"
    return invocations.Invocation(
        id: .some(record),
        by: invocations.By(name: "Ada Lovelace", kind: "person"),
        status: .waiting,
        started_ms: asked_at_ms,
        changes: 0,
        undone: 0,
        undoable: false,
        recorded: true,
        remembered: true,
        person: .some(waiting_for),
        asked: .some(
            invocations.Asked(
                record: invocations.AskedRecord(workspace: asked_in, record: record),
                workspace: asked_in,
                workspace_name: if names {
                    "The Clayton–Lovelace household and everything we keep together"
                } else { "Studio" },
                app: "",
                action: "",
                name: name,
                asked_at_ms: asked_at_ms,
                pressed: pressed,
                offers: if verb != "" and plural != .none and not destructive {
                    [.approve, .approve_and_grant, .decline]
                } else { [.approve, .decline] },
                by: by,
                words: words,
                on: on,
                facts: facts,
                effects: effects,
                destructive: destructive,
                choices: choices,
                verb: verb,
                plural: plural,
                conversation: conversation,
                takes: [],
                many: false,
                kind: "",
                effect: effect,
                form: form,
                files: files,
            ),
        ),
    )
}

/// Ada's opens of an afternoon and two of Mia's, newest first, as the session lists them.
action recents_of_an_afternoon(d: Layout) {
    d.recents.insert(
        LayoutRecent(
            key: "notes:quotes",
            resource: "tl:so.tilo.notes:quotes",
            title: "Quotes for the release notes",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Ada Lovelace",
            at: Time("2026-11-23T16:21:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "tasks:release",
            resource: "tl:so.tilo.lang.tasks:release",
            title: "Release 4.2",
            origin_app: "so.tilo.lang.tasks",
            app_title: "Tasks",
            kind: "so.tilo.lang.tasks.List",
            by: "Ada Lovelace",
            at: Time("2026-11-23T15:47:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "notes:minutes",
            resource: "tl:so.tilo.notes:minutes",
            title: "Minutes of the Tuesday design review, with every decision and who owns it",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Ada Lovelace",
            at: Time("2026-11-23T11:02:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "notes:garden",
            resource: "tl:so.tilo.notes:garden",
            title: "Garden plan",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Mia Clayton",
            at: Time("2026-11-23T16:05:00Z"),
            mine: false,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "chat:launch",
            resource: "tl:so.tilo.lang.chat:launch",
            title: "Launch",
            origin_app: "so.tilo.lang.chat",
            app_title: "Chat",
            kind: "so.tilo.lang.chat.Conversation",
            by: "Mia Clayton",
            at: Time("2026-11-22T09:30:00Z"),
            mine: false,
        ),
    )
}

/// Workspace settings' tabs, as the session names them.
fn staged_ws_tabs() -> List<device.TabLabel> {
    return [
        device.TabLabel(tab: .general, key: "general", label: "General", short: "General"),
        device.TabLabel(tab: .people, key: "people", label: "People", short: "People"),
        device.TabLabel(tab: .agents, key: "agents", label: "Agents", short: "Agents"),
        device.TabLabel(
            tab: .permissions,
            key: "permissions",
            label: "Privacy & Security",
            short: "Privacy",
        ),
        device.TabLabel(tab: .apps, key: "apps", label: "Apps & Files", short: "Apps"),
        device.TabLabel(tab: .emoji, key: "emoji", label: "Emoji", short: "Emoji"),
    ]
}

/// A question workspace settings ask before a change that cannot be taken back with a press.
fn staged_ws_decision(title: Text, confirm: Text) -> device.Decision {
    return device.Decision(
        title: title,
        description: "This cannot be undone.",
        keep: "Keep",
        review: "Review activity",
        confirm: confirm,
    )
}

/// Workspace settings of Studio as its owner Ada sees them, on `tab`: two people beside her, an
/// agent, a permission given, an app's choices and an emoji.
fn staged_ws(tab: device.Tab) -> device.WorkspaceSettings {
    return staged_ws_as(tab, "Owner", true, .none, .none)
}

/// Workspace settings of Studio on `tab` for someone whose role is `role`: whether they may
/// rename it, the servers keeping it, and the agent under review.
fn staged_ws_as(
    tab: device.Tab,
    role: Text,
    can_rename: Bool,
    servers: Option<device.Servers>,
    review: Option<device.AgentReview>,
) -> device.WorkspaceSettings {
    return device.WorkspaceSettings(
        open: true,
        title: "Workspace settings",
        name: "Studio",
        role: role,
        close: "Close",
        tabs: staged_ws_tabs(),
        tab: tab,
        general: device.General(
            identity: device.Group(
                title: "Workspace identity",
                description: "What everyone here sees it called.",
            ),
            name_label: "Workspace name",
            can_rename: can_rename,
            invite: device.Group(title: "Invite people", description: "A link brings someone in."),
            invite_label: "Create invite",
            can_invite: true,
            glance_title: "At a glance",
            stats: [device.Stat(label: "members", value: "3")],
            devices: device.Group(
                title: "Your devices",
                description: "Where this workspace shows.",
            ),
            device_rows: [
                device.WorkspaceDevice(
                    key: "aa11",
                    label: "This computer",
                    toggle: "Shown",
                    shown: true,
                ),
                device.WorkspaceDevice(
                    key: "bb22",
                    label: "Phone",
                    toggle: "Not shown",
                    shown: false,
                ),
            ],
            move_earlier: "Move earlier",
            move_later: "Move later",
            can_move_earlier: false,
            can_move_later: true,
            leave: device.Group(
                title: "Leave workspace",
                description: "It stays with the people in it.",
            ),
            leave_label: "Leave",
            leavable: true,
            delete: .some(
                device.Group(title: "Delete workspace", description: "Everything in it goes."),
            ),
            delete_label: "Delete",
            delete_decision: staged_ws_decision("Delete Studio?", "Delete workspace"),
            servers: servers,
        ),
        people: device.PeoplePane(
            count: "3 people",
            status: "Removing someone takes them out of every document here.",
            header: "People",
            you_tag: "You",
            remove: "Delete",
            people: [
                device.Member(
                    key: "ada",
                    name: "Ada Lovelace",
                    you: true,
                    role: "Owner",
                    offers: .nothing,
                ),
                device.Member(
                    key: "bo",
                    name: "Bo Lindqvist",
                    role: "Editor",
                    role_key: .some("editor"),
                    offers: .role_and_remove,
                    can_manage: true,
                ),
            ],
            roles: [
                device.RoleChoice(key: "viewer", label: "Viewer", allows: "Reads everything"),
                device.RoleChoice(key: "editor", label: "Editor", allows: "Changes documents"),
            ],
            role_editor: device.RoleEditor(
                manage: true,
                title: "Custom roles",
                create: "New role",
                name: "Role name",
                rename: "Rename",
                save: "Save",
                remove_decision: staged_ws_decision("Delete this role?", "Delete role"),
            ),
            empty: device.Empty(title: "Nobody else here", detail: "Invite someone."),
            remove_decision: staged_ws_decision("Remove Bo Lindqvist?", "Remove"),
            may_transfer: role == "Owner",
            transfer: "Hand over",
            transfer_decision: device.Decision(
                title: "Hand the workspace over?",
                description: "It becomes theirs: they decide who is in it, what each of them may do, and what you keep. This cannot be undone.",
                keep: "Keep it",
                confirm: "Hand it over",
            ),
        ),
        agents: device.AgentsPane(
            intro: device.Intro(
                title: "Agents",
                help: "What works here for you.",
                authority: "You manage",
            ),
            add: "New agent",
            create: "Create",
            cancel: "Cancel",
            name: "Agent name",
            model: "Model",
            model_default: "The workspace's default",
            manage: true,
            header: "Agents",
            agents: [
                device.WorkspaceAgent(
                    key: "analyst",
                    name: "Analyst",
                    status: "Added by you",
                    model: "Model: Sonnet from Anthropic",
                ),
            ],
            review: review,
            review_label: "Review access",
            retire_label: "Delete",
            empty: device.Empty(title: "No agents", detail: "Make one to work here."),
        ),
        permissions: device.Permissions(
            intro: device.Intro(
                title: "Privacy & Security",
                help: "Beyond each role.",
                authority: "You manage",
            ),
            manage: true,
            composer: device.Composer(
                header: "Give a permission",
                who: "Who",
                who_agent: "Which agent",
                subjects: [
                    device.Choice(key: "member:bo", label: "Bo Lindqvist"),
                    device.Choice(key: "agent:analyst", label: "Analyst"),
                ],
                nobody: "Nobody to give it to",
                what: "What it allows",
                permissions: [
                    device.Choice(key: "network", label: "Reach the network"),
                    device.Choice(key: "camera", label: "Use the camera"),
                ],
                how_long: "For how long",
                expiries: [
                    device.Choice(key: "always", label: "Until revoked"),
                    device.Choice(key: "until", label: "Until a time"),
                ],
                until_day: "Ends on",
                until_time: "At",
                grant: "Give",
            ),
            documents: .some(
                device.DocumentAccess(
                    title: "Document access",
                    documents: [
                        device.Document(
                            app: "so.tilo.notes",
                            document: "release-notes",
                            label: "Quotes for the release notes",
                            rules: [],
                        ),
                        device.Document(
                            app: "so.tilo.notes",
                            document: "trip",
                            label: "Trip",
                            rules: [],
                        ),
                    ],
                    recipients: [
                        device.Choice(key: "member:bo", label: "Bo Lindqvist"),
                        device.Choice(key: "everyone", label: "Everyone here"),
                    ],
                    levels: [
                        device.Choice(key: "inherit", label: "As their role says"),
                        device.Choice(key: "view", label: "Read"),
                        device.Choice(key: "no-access", label: "No access"),
                    ],
                    document_label: "Document",
                    access_label: "Access",
                    empty: "No documents here yet",
                ),
            ),
            sections: [
                device.Holders(
                    title: "People",
                    permissions: [
                        device.Permission(
                            key: "grant-2",
                            holder: "Bo Lindqvist",
                            detail: "Reach the network, given by you",
                            expiry: "Until revoked",
                        ),
                    ],
                ),
            ],
            revoke: "Revoke",
            empty: device.Empty(title: "Nothing given", detail: "Each role is all anyone has."),
            revoke_decision: staged_ws_decision("Revoke this permission?", "Revoke"),
        ),
        apps: device.AppsPane(
            intro: device.Intro(
                title: "Apps & Files",
                help: "What opens what.",
                authority: "You manage",
            ),
            header: "Kinds of files",
            workspace_choice: "Everyone here",
            your_choice: "You",
            rows: [
                device.AppRow(
                    resource: "ext:md",
                    label: "Markdown",
                    workspace: "Notes",
                    yours: "Writer",
                ),
            ],
            manage: true,
            empty: device.Empty(title: "Nothing opens here yet", detail: "Install an app."),
        ),
        emoji: device.EmojiPane(
            count: "1 emoji",
            help: "Everyone here can use them.",
            add: "Add emoji",
            can_add: true,
            notice: .some(
                device.Refusal(
                    title: "That picture was not added",
                    detail: .some("It is larger than an emoji keeps."),
                ),
            ),
            emoji: [
                device.Emoji(
                    name: "wave",
                    added_by: "Added by you",
                    remove: .some("Remove :wave:"),
                ),
            ],
            empty: device.Empty(title: "No emoji yet", detail: "Add a picture."),
        ),
    )
    // Only the workspace's owner hands it over.
}
