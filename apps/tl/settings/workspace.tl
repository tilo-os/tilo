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
    state agent_model: Text = ""
    state confirming_delete: Bool = false
    state invite_role: Text = "Editor"
    state invite_name: Text = ""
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
                                    ui.Button("Copy the link", size: .small) {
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
            for agent in roster.agents.sort_by(a -> a.created_at) {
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
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: new_agent, placeholder: "A name for a new agent", fill)
                ui.Button("Add an agent", icon: .plus, role: .primary, size: .small) {
                    on press: workspace.create_agent(workspace.agents, name: new_agent)
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(
                    bind: limit_agent,
                    placeholder: "The agent, as the list names it",
                    fill,
                )
                ui.TextInput(bind: limit_dollars, placeholder: "Dollars a day; empty for none")
                ui.Button("Set its limit", size: .small) {
                    on press: workspace.set_agent_spend_limit(
                        workspace.agents,
                        agent: limit_agent,
                        limit_micros: if limit_dollars == "" {
                            .none
                        } else {
                            .some((limit_dollars.to_int() ?? 0) * 1000000)
                        },
                    )
                }
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(
                    bind: limit_agent,
                    placeholder: "The agent, as the list names it",
                    fill,
                )
                ui.TextInput(bind: agent_model, placeholder: "The model it plans with")
                ui.Button("Set its model", size: .small) {
                    on press: workspace.set_agent_model(
                        workspace.agents,
                        agent: limit_agent,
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
                    secondary: "Read: {answer_said(answer.read)} · Change: {answer_said(answer.change)} · Outside: {answer_said(answer.outside)}",
                    note: answer_narrowed(answer),
                    description: answer_effects(answer.app),
                    badge: answer_set_here(answer),
                    icon: .bot,
                ) {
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
    ui.Section("Permissions") {
        ui.Text(
            "What the workspace grants beyond a person's role: each with what it allows and whom, and the way to take it back. Only an owner or an administrator may.",
            role: .caption,
            secondary: true,
        )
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
                                on press: workspace.access.revoke(id: grant.id)
                            }
                        }
                    }
                }
            }
        }
    }
    if let documents = access.documents {
        ui.Section("Who may read documents") {
            ui.Text(
                "Each published document, its app's documents and the workspace's own, with who may read or change it. Changing one belongs to whoever administers the workspace.",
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
