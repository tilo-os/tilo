/// The workspace in front: who is in it and what part each holds, the agents that work here, what
/// the workspace granted beyond those roles, and which app opens which kind of file. Every fact is
/// read from the workspace's own governance (`workspace.access`, the session's reading), and every
/// choice is that resource's own verb: a change here is the change an agent, a script and another
/// device make, decided by the workspace's rules whatever this page offered.
view workspace_pane() {
    state name: Text = ""
    state new_role: Text = ""
    state new_agent: Text = ""
    state limit_agent: Text = ""
    state limit_dollars: Text = ""
    state model_agent: Text = ""
    state agent_model: Text = ""
    state confirming_delete: Bool = false
    state invite_role: Text = "Editor"
    state invite_name: Text = ""
    // The grant composer: who, what and for how long, first in the session's order until the
    // person picks, and the day and time an `until` permission ends.
    state grant_who: Text = ""
    state grant_what: Text = ""
    state grant_expiry: Text = ""
    state grant_day: Option<Time> = .none
    state grant_at: Option<Time> = .none
    // A drive the composer gives: the device it is for, and the kinds of action it covers.
    state drive_target: Text = ""
    state drive_kinds: Text = "read"
    // The change asked about before it is made: handing the workspace over, or taking a
    // permission back.
    state confirming_transfer: Bool = false
    state transfer_to: Text = ""
    state transfer_name: Text = ""
    state confirming_revoke: Bool = false
    state revoke_id: Text = ""
    state revoke_holder: Text = ""
    let access = workspace.access
    if let gov = access.governance {
        ui.Section("This workspace") {
            if gov.can_rename {
                row(gap: .related, align: .center, wrap: true) {
                    ui.TextInput(bind: name, placeholder: gov.name, fill)
                    ui.Button("Rename", size: .small) {
                        on press: session.rename(workspace: gov.workspace, name: name.trim())
                    }
                }
            } else {
                ui.PropertyList {
                    ui.Property("Name", gov.name)
                }
            }
            ui.PropertyList {
                ui.Property(
                    "Its own",
                    if gov.sole_member {
                        "Only you are in it"
                    } else { "Shared with the people below" },
                )
                ui.Property("Its agents", "{access.agent_answers.len()} answered")
            }
            if not gov.holders.is_empty() {
                ui.Section("Where it is kept") {
                    for holder in gov.holders {
                        ui.ListRow(holder.name, secondary: holder_words(holder), icon: .hard_drive)
                    }
                }
            }
            if gov.can_invite {
                ui.Section("Invite someone") {
                    ui.Text(
                        "An invitation is a link into this workspace at the part you choose. Hand it to them however you like; their device joins with it.",
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .related, align: .center, wrap: true) {
                        ui.TextInput(
                            bind: invite_name,
                            placeholder: "What the invitation calls them",
                            fill,
                        )
                        ui.Dropdown(
                            bind: invite_role,
                            options: [
                                "Viewer",
                                "Commenter",
                                "Editor",
                                "Moderator",
                                "Administrator",
                            ],
                            caption: "The part it brings them in at",
                        )
                        ui.Button(
                            "Make an invitation",
                            icon: .user_plus,
                            role: .primary,
                            size: .small,
                        ) {
                            on press: device.issue_invitation(
                                device.invite,
                                role: .some(invite_role),
                                invitee_name: if invite_name == "" {
                                    .none
                                } else { .some(invite_name) },
                                workspace: .some(gov.workspace),
                            )
                        }
                    }
                    read_pane(of: device.invite, what: "The invitation") {
                        if device.invite.link != "" {
                            ui.ListRow(
                                "The invitation",
                                secondary: device.invite.link,
                                icon: .link,
                            ) {
                                trailing: {
                                    ui.Button("Copy the link", icon: .copy, size: .small) {
                                        on press: copy_invite(device.invite.link)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                if gov.leavable {
                    ui.Button("Leave this workspace", icon: .log_out) {
                        on press: session.leave_workspace()
                    }
                }
                if gov.deletable {
                    ui.Button(
                        "Delete it, with everything in it",
                        icon: .trash,
                        role: .destructive,
                    ) {
                        on press: set(confirming_delete, true)
                    }
                }
            }
            ui.ModalDialog(
                title: "Delete {gov.name}?",
                secondary: "Keep it",
                primary: "Delete it everywhere",
                destructive: true,
                open: confirming_delete,
            ) {
                on act_primary: session.delete_workspace(workspace: gov.workspace)
                on act_secondary: set(confirming_delete, false)
                on dismiss: set(confirming_delete, false)
                ui.Text(
                    "It is yours alone and on this device only, so deleting it here deletes it everywhere. What it holds goes with it.",
                    role: .caption,
                )
            }
            ui.ModalDialog(
                title: "Hand the workspace over?",
                description: "It becomes theirs: they decide who is in it, what each of them may do, and what you keep. This cannot be undone.",
                secondary: "Keep it",
                tertiary: "Review activity first",
                primary: "Hand it over",
                destructive: true,
                open: confirming_transfer,
            ) {
                on act_primary: workspace.access
                    .transfer_ownership(person: transfer_to)
                    .then(set(confirming_transfer, false))
                on act_secondary: set(confirming_transfer, false)
                on act_tertiary: workspace.access
                    .review_activity()
                    .then(set(confirming_transfer, false))
                on dismiss: set(confirming_transfer, false)
                ui.Text("To {transfer_name}", role: .caption, secondary: true)
            }
        }
        ui.Section("People") {
            ui.Text(
                if gov.can_govern {
                    "Their role says what they may do here. The workspace is the owner's; its role is a fact, not a choice."
                } else {
                    "Their role says what they may do here. Changing one belongs to whoever governs this workspace."
                },
                role: .caption,
                secondary: true,
            )
            for person in gov.people {
                ui.ListRow(
                    person_name(person),
                    secondary: person_words(person),
                    icon: if person.owner { .key } else { .user },
                    selected: person.you,
                ) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            if person.owner {
                                ui.Chip("Owner", tone: .neutral)
                            }
                            if person.administrator {
                                ui.Chip("Administrator", tone: .neutral)
                            }
                            if person.can_change {
                                ui.MenuButton(
                                    "Change {person_name(person)}'s role",
                                    icon: .ellipsis,
                                ) {
                                    for role in gov.roles {
                                        ui.MenuItem(role.name) {
                                            on choose: workspace.access.set_role(
                                                person: person.person,
                                                role: role.id,
                                            )
                                        }
                                    }
                                }
                            } else if not person.owner {
                                ui.Chip(person.role_name, tone: .neutral)
                            }
                            if person.can_change and not gov.custom_roles.is_empty() {
                                ui.MenuButton(
                                    "Roles of the workspace's own for {person_name(person)}",
                                    icon: .shield,
                                    icon_only: true,
                                ) {
                                    for role in gov.custom_roles {
                                        ui.MenuItem(
                                            if person.custom_roles.contains(role.id) {
                                                "Take {role.name} back"
                                            } else { "Give {role.name}" },
                                        ) {
                                            on choose: workspace.access.set_custom_role(
                                                person: person.person,
                                                role: role.id,
                                                assigned: not person.custom_roles.contains(role.id),
                                            )
                                        }
                                    }
                                }
                            }
                            if person.can_remove {
                                ui.Button(
                                    "Remove {person_name(person)}",
                                    icon: .trash,
                                    icon_only: true,
                                    role: .destructive,
                                    size: .small,
                                ) {
                                    on press: workspace.access.remove_member(person: person.person)
                                }
                            }
                            if gov.can_transfer and not person.you and not person.owner {
                                ui.Button("Hand over", role: .secondary, size: .small) {
                                    on press: set(transfer_to, person.person)
                                        .then(
                                            set(transfer_name, person_name(person)),
                                        )
                                        .then(
                                            set(confirming_transfer, true),
                                        )
                                }
                            }
                        }
                    }
                }
            }
        }
        ui.Section("Roles of the workspace's own") {
            ui.Text(
                "Roles this workspace defines for itself, each with its own rules: give one to a person from their row.",
                role: .caption,
                secondary: true,
            )
            if gov.custom_roles.is_empty() {
                ui.Text("No role of your own yet.", role: .caption)
            }
            for role in gov.custom_roles {
                custom_role_row(role)
            }
            if gov.can_administer {
                row(gap: .related, align: .center, wrap: true) {
                    ui.TextInput(bind: new_role, placeholder: "A name for a role of your own", fill)
                    ui.Button("Create the role", icon: .plus, size: .small) {
                        on press: workspace.access.define_role(role: "", name: new_role)
                    }
                }
            }
        }
    } else {
        ui.EmptyState(
            "No workspace is open",
            message: "The people and their roles belong to the workspace in front.",
            icon: .users,
            inline: true,
        )
    }
    ui.Section("Agents") {
        let roster = workspace.agents
        std.readable(of: workspace.agents, message: "The workspace's agents could not be read") {
            if roster.agents.is_empty() {
                ui.Text("No agent works in this workspace yet.", role: .caption, secondary: true)
            }
            let sorted_agents = roster.agents.sort_by(a -> a.created_at)
            for agent in sorted_agents {
                // The agent is its place, which a link names
                // (`settings://workspace/agent/<id>`): the page opens on it.
                ui.Section(name: "agent/{agent.id}") {
                    ui.ListRow(agent.name, secondary: agent_words(agent), icon: .bot) {
                        trailing: {
                            row(gap: .tight, align: .center, wrap: true) {
                                ui.Chip(
                                    agent_state_words(agent.state),
                                    tone: if agent.state == .active { .success } else { .neutral },
                                )
                                ui.MenuButton("Manage {agent.name}", icon: .ellipsis) {
                                    if agent.state == .paused {
                                        ui.MenuItem("Let it work again") {
                                            on choose: workspace.resume_agent(
                                                workspace.agents,
                                                agent: agent.id,
                                            )
                                        }
                                    } else {
                                        ui.MenuItem("Pause it") {
                                            on choose: workspace.pause_agent(
                                                workspace.agents,
                                                agent: agent.id,
                                            )
                                        }
                                    }
                                    ui.MenuItem(
                                        "Take it out of the workspace",
                                        destructive: true,
                                        icon: .trash,
                                    ) {
                                        on choose: workspace.retire_agent(
                                            workspace.agents,
                                            agent: agent.id,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: new_agent, placeholder: "A name for a new agent", fill)
                ui.Button("Add an agent", icon: .plus, role: .primary, size: .small) {
                    on press: workspace.create_agent(workspace.agents, name: new_agent)
                }
            }
            let chosen_limit_agent = sorted_agents.find(a -> a.id == limit_agent)
                ?? sorted_agents.first()
            let chosen_model_agent = sorted_agents.find(a -> a.id == model_agent)
                ?? sorted_agents.first()
            row(gap: .related, align: .center, wrap: true) {
                if not sorted_agents.is_empty() {
                    ui.Dropdown(
                        bind: limit_agent,
                        options: sorted_agents.map(a -> a.name),
                        values: sorted_agents.map(a -> a.id),
                        caption: "Agent",
                    )
                } else {
                    ui.TextInput(
                        bind: limit_agent,
                        placeholder: "The agent, as the list names it",
                        fill,
                    )
                }
                ui.TextInput(bind: limit_dollars, placeholder: "Dollars a day; empty for none")
                ui.Button("Set its limit", size: .small) {
                    on press: workspace.set_agent_spend_limit(
                        workspace.agents,
                        agent: if limit_agent != "" {
                            limit_agent
                        } else { chosen_limit_agent?.id ?? "" },
                        limit_micros: if limit_dollars == "" {
                            .none
                        } else {
                            .some((limit_dollars.to_int() ?? 0) * 1000000)
                        },
                    )
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                if not sorted_agents.is_empty() {
                    ui.Dropdown(
                        bind: model_agent,
                        options: sorted_agents.map(a -> a.name),
                        values: sorted_agents.map(a -> a.id),
                        caption: "Agent",
                    )
                } else {
                    ui.TextInput(
                        bind: model_agent,
                        placeholder: "The agent, as the list names it",
                        fill,
                    )
                }
                ui.TextInput(bind: agent_model, placeholder: "The model it plans with")
                ui.Button("Set its model", size: .small) {
                    on press: workspace.set_agent_model(
                        workspace.agents,
                        agent: if model_agent != "" {
                            model_agent
                        } else { chosen_model_agent?.id ?? "" },
                        model: if agent_model == "" { .none } else { .some(agent_model) },
                    )
                }
            }
            ui.Text(
                "An agent acts as the person it works for. What it may do here is the workspace's grants on it, listed under Permissions.",
                role: .caption,
                secondary: true,
            )
        }
    }
    if let emoji = access.emoji {
        ui.Section("Emoji") {
            ui.Text(
                "Pictures of the workspace's own, drawn wherever :name: is said in any app of the workspace. A picture is kept small; the workspace's own service makes it fit.",
                role: .caption,
                secondary: true,
            )
            if emoji.can_add {
                ui.Button("Add a picture", icon: .image_plus) {
                    on press: file.choose(
                        add_emoji_picture(),
                        accept: ["image/png", "image/jpeg", "image/webp"],
                    )
                }
            }
            if emoji.emoji.is_empty() {
                ui.Text("The workspace has no emoji of its own yet.", role: .caption)
            }
            for one in emoji.emoji {
                ui.ListRow(
                    ":{one.name}:",
                    secondary: if one.mine { "Yours" } else { "Added by someone here" },
                    icon: .smile,
                ) {
                    trailing: {
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Avatar(
                                name: ":{one.name}:",
                                picture: "data:image/png;base64,{one.picture}",
                            )
                            if one.can_remove {
                                ui.Button(
                                    "Remove :{one.name}:",
                                    icon: .trash,
                                    icon_only: true,
                                    role: .destructive,
                                    size: .small,
                                ) {
                                    on press: workspace.access.remove_emoji(name: one.name)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if not access.agent_answers.is_empty() or not access.agent_exceptions.is_empty() {
        ui.Section("What agents may do") {
            ui.Text(
                "What one of the workspace's people answered for an agent, app by app. An answer follows the agent's admission until one is given here; taking them back follows it again.",
                role: .caption,
                secondary: true,
            )
            for answer in access.agent_answers {
                ui.ListRow(
                    "{agent_name(answer.agent)} in {answer.app}",
                    note: answer_narrowed(answer),
                    description: answer_effects(answer.app),
                    badge: answer_set_here(answer),
                    icon: .bot,
                ) {
                    below: {
                        ui.Facts {
                            ui.Fact(answer_said(answer.read), label: "Read")
                            ui.Fact(answer_said(answer.change), label: "Change")
                            ui.Fact(answer_said(answer.outside), label: "Outside")
                        }
                    }
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            answer_menu(answer, "Read", "read", answer.read_choices)
                            answer_menu(answer, "Change", "change", answer.change_choices)
                            answer_menu(answer, "Outside", "outside", answer.outside_choices)
                            ui.Button("Follow its admission", icon: .undo_2, size: .small) {
                                on press: workspace.access.reset_agent_answers(
                                    agent: answer.agent,
                                    person: answer.person,
                                    app: answer.app,
                                )
                            }
                        }
                    }
                }
            }
            if not access.agent_exceptions.is_empty() {
                ui.Section("Always allowed") {
                    ui.Text(
                        "Actions its person always allowed it, without asking first.",
                        role: .caption,
                        secondary: true,
                    )
                    for one in access.agent_exceptions {
                        ui.ListRow(
                            "{agent_name(one.agent)}: {one.action} in {one.app}",
                            icon: .zap,
                        ) {
                            trailing: {
                                ui.Button("Ask again", size: .small) {
                                    on press: workspace.access.reset_agent_exception(
                                        agent: one.agent,
                                        person: one.person,
                                        app: one.app,
                                        kind: one.kind,
                                        action: one.action,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if not access.agent_devices.is_empty() {
        ui.Section("Agents on devices") {
            ui.Text(
                "An agent uses a device's own settings, windows and terminals only where the device's person lets it. Your own device lets your agent on as you start it there; keep it off here and it stays off.",
                role: .caption,
                secondary: true,
            )
            for one in access.agent_devices {
                ui.ListRow(
                    "{agent_name(one.agent)} on {device_name(access, one.device)}",
                    note: if one.allowed { "May use it" } else { "Kept off" },
                    icon: .bot,
                ) {
                    trailing: {
                        if one.can_change {
                            if one.allowed {
                                ui.Button("Keep it off", icon: .ban, size: .small) {
                                    on press: workspace.access.set_agent_device(
                                        id: one.id,
                                        allowed: false,
                                    )
                                }
                            } else {
                                ui.Button("Let it use the device", size: .small) {
                                    on press: workspace.access.set_agent_device(
                                        id: one.id,
                                        allowed: true,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    ui.Section("Permissions") {
        ui.Text(
            "What the workspace grants beyond a person's role: each with what it allows and whom, and the way to take it back. Only an owner or an administrator may.",
            role: .caption,
            secondary: true,
        )
        if let gov = access.governance {
            if gov.can_grant {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Button("Review activity", icon: .history) {
                        on press: workspace.access.review_activity()
                    }
                }
                let permission = gov.permissions.find(x -> x.key == grant_what)
                    ?? gov.permissions.first()
                let what = permission?.key ?? ""
                let apps = gov.subjects.filter(x -> x.key.starts_with("app:"))
                let subjects = if what == "drives" { apps } else { gov.subjects }
                let subject = subjects.find(x -> x.key == grant_who) ?? subjects.first()
                let device = gov.holders.find(x -> x.device == drive_target) ?? gov.holders.first()
                let lasts = if grant_expiry == "" {
                    gov.expiries.first()?.key ?? ""
                } else { grant_expiry }
                ui.Section("Grant a permission") {
                    if subject == .none {
                        ui.Text(
                            "Nobody to grant to yet. Invite someone, or open an app here.",
                            role: .caption,
                            secondary: true,
                        )
                    }
                    row(gap: .related, align: .start, wrap: true) {
                        if subject != .none {
                            ui.Dropdown(
                                bind: grant_who,
                                options: subjects.map(x -> x.label),
                                values: subjects.map(x -> x.key),
                                caption: "Who",
                            )
                        }
                        if permission != .none {
                            ui.Dropdown(
                                bind: grant_what,
                                options: gov.permissions.map(x -> x.label),
                                values: gov.permissions.map(x -> x.key),
                                caption: "What it allows",
                            ) {
                                // Driving picks the app and the device it would use first, so the
                                // composer names them on its faces before the person chooses.
                                on change(picked): set(
                                        grant_what,
                                        gov.permissions
                                            .find(
                                                x -> x.key == picked or x.label == picked,
                                            )
                                            ?.key
                                            ?? "",
                                    )
                                    .then(
                                        set(
                                            grant_who,
                                            if gov.permissions
                                                .find(
                                                    x -> x.key == picked or x.label == picked,
                                                )
                                                ?.key
                                                == "drives" {
                                                apps.first()?.key ?? ""
                                            } else { gov.subjects.first()?.key ?? "" },
                                        ),
                                    )
                                    .then(
                                        set(
                                            drive_target,
                                            if gov.permissions
                                                .find(
                                                    x -> x.key == picked or x.label == picked,
                                                )
                                                ?.key
                                                == "drives" {
                                                gov.holders.first()?.device ?? ""
                                            } else { drive_target },
                                        ),
                                    )
                            }
                        }
                    }
                    if what == "drives" {
                        if device == .none {
                            ui.Text("No device to drive yet.", role: .caption, secondary: true)
                        }
                        row(gap: .related, align: .start, wrap: true) {
                            if device != .none {
                                ui.Dropdown(
                                    bind: drive_target,
                                    options: gov.holders.map(x -> x.name),
                                    values: gov.holders.map(x -> x.device),
                                    caption: "The device",
                                )
                            }
                        }
                        ui.Text("What it may do there", role: .caption, secondary: true)
                        ui.ToggleGroup(label: "What it may do there") {
                            ui.Segment("Read", chosen: drive_kinds == "read") {
                                on press: set(drive_kinds, "read")
                            }
                            ui.Segment("Everything", chosen: drive_kinds == "all") {
                                on press: set(drive_kinds, "all")
                            }
                        }
                        row(gap: .related) {
                            ui.Button("Grant", icon: .check, role: .primary) {
                                on press: grant_drive(
                                    gov.workspace,
                                    app_id(subject?.key ?? ""),
                                    device?.device ?? "",
                                    drive_kinds,
                                )
                            }
                        }
                    } else {
                        ui.Text("For how long", role: .caption, secondary: true)
                        ui.ToggleGroup(label: "For how long") {
                            for choice in gov.expiries {
                                ui.Segment(choice.label, chosen: choice.key == lasts) {
                                    on press: set(grant_expiry, choice.key)
                                }
                            }
                        }
                        if lasts == "until" {
                            row(gap: .related, align: .center, wrap: true) {
                                ui.DateField(label: "Ends on", optional: true) {
                                    on change(picked: Time): set(grant_day, .some(picked))
                                }
                                ui.TimePicker(bind: grant_at, label: "At", step: 15)
                            }
                        }
                        row(gap: .related) {
                            ui.Button("Grant", icon: .check, role: .primary) {
                                on press: grant_permission(
                                    subject?.key ?? "",
                                    permission?.key ?? "",
                                    lasts,
                                    grant_day,
                                    grant_at,
                                )
                            }
                        }
                    }
                }
            }
        }
        let shown = permissions_of(access)
        if shown.is_empty() {
            ui.Text(
                "The workspace grants nothing beyond its roles and its own documents.",
                role: .caption,
            )
        }
        for grant in shown {
            ui.ListRow(grant.holder, secondary: grant.allows, icon: .shield) {
                trailing: {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.Text(grant.expiry, role: .caption, secondary: true)
                        if grant.granted_by != "" {
                            ui.Text("Given by {grant.granted_by}", role: .caption, secondary: true)
                        }
                        ui.Chip(grant.section, tone: .neutral)
                        if grant.can_revoke {
                            ui.Button("Take it back", icon: .x, role: .destructive, size: .small) {
                                on press: set(revoke_id, grant.id)
                                    .then(
                                        set(revoke_holder, grant.holder),
                                    )
                                    .then(
                                        set(confirming_revoke, true),
                                    )
                            }
                        }
                    }
                }
            }
        }
        ui.ModalDialog(
            title: "Take back this permission?",
            description: "It stops applying at once. Review its activity first if you are unsure.",
            secondary: "Keep permission",
            tertiary: "Review activity first",
            primary: "Take back permission",
            destructive: true,
            open: confirming_revoke,
        ) {
            on act_primary: workspace.access
                .revoke(id: revoke_id)
                .then(set(confirming_revoke, false))
            on act_secondary: set(confirming_revoke, false)
            on act_tertiary: workspace.access.review_activity().then(set(confirming_revoke, false))
            on dismiss: set(confirming_revoke, false)
            ui.Text(revoke_holder, role: .caption, secondary: true)
        }
    }
    if let documents = access.documents {
        ui.Section("Who may read documents") {
            ui.Text(
                "Each published document, its app's documents and the workspace's own, with who may read or change it. Changing one belongs to whoever administers the workspace.",
                role: .caption,
                secondary: true,
            )
            ui.Text(
                "Workspace members share the workspace's encryption keys, so strictly confidential documents belong in their own workspace.",
                role: .caption,
                secondary: true,
            )
            if documents.is_empty() {
                ui.Text("No document is published here to set a rule for.", role: .caption)
            }
            for entry in documents {
                ui.ListRow(
                    document_name(entry),
                    secondary: if entry.rules.is_empty() {
                        "Its app's rule decides"
                    } else { "{entry.rules.len()} rules of its own" },
                    icon: .file_text,
                ) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            for rule in entry.rules {
                                ui.MenuButton(
                                    "{who_text(rule.recipient)}: {rule.access}",
                                    icon: .shield,
                                ) {
                                    document_choices(entry, rule.recipient, "view")
                                    document_choices(entry, rule.recipient, "edit")
                                    document_choices(entry, rule.recipient, "no-access")
                                    document_choices(entry, rule.recipient, "inherit")
                                }
                            }
                            if let gov = access.governance {
                                if gov.can_administer {
                                    ui.MenuButton("Who may read it", icon: .shield) {
                                        document_choices(entry, "everyone", "view")
                                        for role in gov.custom_roles {
                                            document_choices(entry, "role:" + role.id, "view")
                                        }
                                        for person in gov.people {
                                            document_choices(
                                                entry,
                                                "member:" + person.person,
                                                "view",
                                            )
                                        }
                                    }
                                    ui.MenuButton("Who may change it", icon: .pencil) {
                                        document_choices(entry, "everyone", "edit")
                                        for role in gov.custom_roles {
                                            document_choices(entry, "role:" + role.id, "edit")
                                        }
                                        for person in gov.people {
                                            document_choices(
                                                entry,
                                                "member:" + person.person,
                                                "edit",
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
    if let defaults = access.defaults {
        ui.Section("Default apps") {
            ui.Text(
                "Which app opens each kind of file or link here. The workspace's choice is for everyone; yours is yours alone.",
                role: .caption,
                secondary: true,
            )
            for entry in defaults {
                ui.ListRow(entry.label, secondary: "Here: {entry.workspace}", icon: .layout_grid) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            ui.Text("Yours: {entry.yours}", role: .caption, secondary: true)
                            ui.Button("Everyone", size: .small) {
                                on press: workspace.access.next_default(resource: entry.resource)
                            }
                            ui.Button("Mine", size: .small) {
                                on press: workspace.access.next_personal_default(
                                    resource: entry.resource,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
    if not access.known {
        ui.Text(
            "The workspace's access can't be read here yet; open the workspace and it shows.",
            role: .caption,
            secondary: true,
        )
    }
}

/// What a person is called here: their name, You for the person reading it, and their person id
/// where the workspace knows no name for them.
fn person_name(person: workspace.Person) -> Text {
    if person.you {
        "You"
    } else if person.name != "" { person.name } else { short_id(person.person) }
}

/// The first eight characters of a person id, so a row names who it is without the whole key.
fn short_id(id: Text) -> Text {
    if id.len() > 8 { "{id.slice(0, 8)}…" } else { id }
}

/// A person's part, in a line: their role.
fn person_words(person: workspace.Person) -> Text {
    person.role_name
}

/// What an agent plans with, in a line: the model, or the workspace's own.
fn agent_words(agent: workspace.Agent) -> Text {
    if let model = agent.model { model } else { "This workspace's model" }
}

/// How an agent stands, in the person's words.
fn agent_state_words(state: workspace.AgentState) -> Text {
    if state == .active { "Active" } else if state == .paused { "Paused" } else { "Retired" }
}

/// The workspace in front's grants: what it grants beyond its roles and its own documents. Every
/// workspace's when no workspace is open here.
fn permissions_of(access: workspace.Access) -> List<workspace.AccessEntry> {
    let workspace_id = if let gov = access.governance { gov.workspace } else { "" }
    access.workspaces
        .filter(w -> workspace_id == "" or w.id == workspace_id)
        .flat_map(w -> w.grants)
}

/// One choice in a document's rule menus: who is given it, and what.
view document_choices(entry: workspace.DocumentAccess, who: Text, allowed: Text) {
    ui.MenuItem("{who_text(who)}: {access_rule_words(allowed)}") {
        on choose: workspace.access.set_document_access(
            who: who,
            app: entry.app,
            document: entry.document,
            rule: allowed,
        )
    }
}

/// Who a rule names, in the person's words.
fn who_text(who: Text) -> Text {
    if who == "everyone" {
        "Everyone"
    } else if who.starts_with("role:") {
        who.slice(5, who.len())
    } else if who.starts_with("member:") { short_id(who.slice(7, who.len())) } else { who }
}

/// What access a rule gives, in the person's words.
fn access_rule_words(access: Text) -> Text {
    if access == "edit" {
        "may change it"
    } else if access == "view" {
        "may read it"
    } else if access == "no-access" { "may not read it" } else { "its app's rule again" }
}

/// A document's name: its app's and its key, or the workspace's own documents.
fn document_name(entry: workspace.DocumentAccess) -> Text {
    if entry.app == "" {
        "The workspace's own documents"
    } else if entry.document == "" {
        "Every document of {entry.app}"
    } else { "{entry.app}: {entry.document}" }
}

/// An agent's answer, in the person's words.
fn answer_said(answer: Text) -> Text {
    if answer == "allow" {
        "Allowed"
    } else if answer == "ask" {
        "Ask first"
    } else if answer == "deny" { "Not allowed" } else { "Its admission's" }
}

/// One menu of answers for an agent in an app: the answers its person may give there, in the
/// workspace's own order, so a control never offers one the workspace refuses.
view answer_menu(answer: workspace.AgentAnswer, what: Text, kind: Text, choices: List<Text>) {
    ui.MenuButton(what, icon: .ellipsis) {
        if choices.contains("allow") {
            ui.MenuItem("Allow") {
                on choose: workspace.access.set_agent_answer(
                    agent: answer.agent,
                    person: answer.person,
                    app: answer.app,
                    kind: kind,
                    answer: "allow",
                )
            }
        }
        if choices.contains("ask") {
            ui.MenuItem("Ask first") {
                on choose: workspace.access.set_agent_answer(
                    agent: answer.agent,
                    person: answer.person,
                    app: answer.app,
                    kind: kind,
                    answer: "ask",
                )
            }
        }
        if choices.contains("deny") {
            ui.MenuItem("Not allowed") {
                on choose: workspace.access.set_agent_answer(
                    agent: answer.agent,
                    person: answer.person,
                    app: answer.app,
                    kind: kind,
                    answer: "deny",
                )
            }
        }
    }
}

/// Whether the workspace keeps an answer here, rather than following the agent's admission.
fn answer_set_here(answer: workspace.AgentAnswer) -> Text {
    if answer.read_explicit or answer.change_explicit or answer.outside_explicit {
        return "Set here"
    }
    return ""
}

/// What the person's own account rows reach outside the apps, where their name does not say it.
fn answer_effects(package: Text) -> Text {
    if package == "tilo.host" {
        return "Creating, branching, entering and deleting your workspaces."
    }
    if package == "tilo.workspace" {
        return "Inviting and removing people, their roles and bans, and the workspace's settings."
    }
    return ""
}

/// What an agent's row says where its person's answers for other apps refuse it here.
fn answer_narrowed(answer: workspace.AgentAnswer) -> Text {
    if answer.read_narrowed or answer.change_narrowed or answer.outside_narrowed {
        return "Not allowed here: its person answered for other apps and none here."
    }
    return ""
}

/// What a device holding the workspace reads of it, in the person's words.
fn holder_words(holder: workspace.Holder) -> Text {
    if not holder.reads {
        "Keeps an encrypted copy and reads none of it"
    } else if holder.cloud {
        "Reads the workspace, and so can the cloud provider"
    } else { "Reads the workspace" }
}

/// A device's name, by its key: what it calls itself where it holds the workspace, its key's
/// start where it holds none.
fn device_name(access: workspace.Access, device: Text) -> Text {
    if let gov = access.governance {
        if let found = gov.holders.find(x -> x.device == device) {
            return found.name
        }
    }
    short_id(device)
}

/// An agent's name, by the id the answers name it with.
fn agent_name(id: Text) -> Text {
    let roster = workspace.agents
    if let found = roster.agents.filter(a -> a.id == id).first() {
        found.name
    } else { short_id(id) }
}

/// Put an invitation's link on the clipboard, to hand to whoever is being invited.
action copy_invite(link: Text) uses clipboard (icon: .copy, label: "Copy the invitation link") {
    clipboard.copy(link)
}

/// Add the picture `file` holds to the workspace's emoji: the session reads it on this device,
/// makes it small and adds it under a name from its file name.
action add_emoji_picture(file: File) (
    icon: .image_plus,
    label: "Add a picture to the workspace's emoji",
) {
    workspace.access.add_emoji(name: "", path: file.url)
}

/// Give `subject` the permission `permission` for as long as `lasts` says: an `until` one ends
/// on `day` at the time of day `at`, and is given once both are picked and still ahead.
action grant_permission(
    subject: Text,
    permission: Text,
    lasts: Text,
    day: Option<Time>,
    at: Option<Time>,
) uses time (label: "Give a permission") {
    require subject != "" and permission != "" "Choose who it is for and what it allows"
    require lasts != "until" or grant_ends(day, at, now) != .none "Pick a day and a time still ahead for it to end"
    workspace.access.grant(
        subject: subject,
        permission: permission,
        until: if lasts == "until" { grant_ends(day, at, now) } else { .none },
    )
}

/// The moment a permission picked to end on `day` at the time of day `at` ends, in Unix
/// milliseconds: none until both are picked, and none for one already past at `moment`.
fn grant_ends(day: Option<Time>, at: Option<Time>, moment: Time) -> Option<Int> {
    if let d = day, t = at {
        let ends = d + (t.time_of_day() - d.time_of_day())
        if ends > moment {
            if let epoch = Time.from_wall("UTC", "1970-01-01T00:00:00") {
                return .some((ends - epoch).seconds() * 1000)
            }
        }
    }
    return .none
}

/// Let `app` drive the device `device` here, for `kinds` of action, through the access verb that
/// asks the workspace's own app-grant action: the change is the workspace's, decided where it is
/// made, and the page stays UI over it.
action grant_drive(scope: Text, package: Text, device: Text, kinds: Text) (
    label: "Let an app drive a device",
) {
    require package != "" and device != "" "Choose the app and the device it may drive"
    workspace.access.set_drive(
        workspace: scope,
        app: package,
        device: device,
        kinds: kinds,
        allowed: true,
    )
}

/// The app a subject names, `app:<id>`, by its package id.
fn app_id(subject: Text) -> Text {
    if subject.starts_with("app:") { subject.slice(4, subject.len()) } else { subject }
}

/// One of the workspace's own roles: its name, and a field to rename it.
template view custom_role_row(role: workspace.CustomRole) {
    state typed: Text = ""
    ui.ListRow(role.name, secondary: role.id, icon: .shield) {
        trailing: {
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: typed, placeholder: "A new name for it")
                ui.Button("Rename it", size: .small) {
                    on press: workspace.access.define_role(role: role.id, name: typed)
                }
                ui.Button(
                    "Remove",
                    icon: .trash,
                    icon_only: true,
                    role: .destructive,
                    size: .small,
                ) {
                    on press: workspace.access.remove_custom_role(role: role.id)
                }
            }
        }
    }
}
