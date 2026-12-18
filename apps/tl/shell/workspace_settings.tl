/// Workspace settings: the lens the top bar's workspace name opens, with a tab for each part of
/// the workspace a person looks after — its name, devices and servers; its people and roles; its
/// agents and what each may do; the permissions it gives; which app opens each kind of file; and
/// its emoji. The session keeps what they show, already in the person's words and saying which
/// controls the person may use, and carries out every choice on the workspace's own paths, which
/// check again whether the person may (`desktop:workspace-settings`). A change that cannot be
/// taken back with a press asks first, in the sheet's place: Keep, which Enter and Escape answer,
/// the way to the workspace's activity, and the change itself.
view workspace_settings_sheet() {
    let s = device.workspace_settings
    // The name as typed: it follows the workspace's until the person changes it.
    state name: Text = device.workspace_settings.name
    // The change asked about before it is made: `remove-member`, `transfer-ownership`,
    // `remove-role`, `revoke` or `delete-workspace`, with whom or what it is about.
    state confirming: Text = ""
    state confirming_key: Text = ""
    state confirming_name: Text = ""
    if s.open {
        if confirming != "" {
            ws_decision(s, confirming, confirming_key, confirming_name)
        } else {
            ui.ModalDialog(
                title: s.name,
                icon: .layout_grid,
                description: s.role,
                open: true,
                secondary: s.close,
                width: 760.0,
            ) {
                on act_secondary: ws_close(name)
                // Escape in an agent's review goes back to the agents; elsewhere it closes.
                on dismiss: if s.tab == .agents and s.agents.review != .none {
                    device.end_review(s)
                } else { ws_close(name) }
                stack(gap: .section) {
                    // The tab showing is the session's: a press asks for another, and the
                    // strip shows it once the session does, with its page.
                    ui.ViewTabs(
                        label: s.title,
                        selected: s.tabs.map(t -> t.tab).index_of(s.tab) ?? 0,
                    ) {
                        for t in s.tabs {
                            ui.Segment(t.label)
                        }
                        on change(i): ws_show_tab(i, name)
                    }
                    if let notice = s.notice {
                        ui.Banner(
                            notice.title,
                            message: notice.detail,
                            kind: if notice.done { .success } else { .error },
                        ) {
                            on dismiss: device.dismiss_notice(s)
                        }
                    }
                    if s.tab == .general {
                        ws_general(s, name, confirming, confirming_key, confirming_name)
                    } else if s.tab == .people {
                        ws_people(s, confirming, confirming_key, confirming_name)
                    } else if s.tab == .agents {
                        ws_agents(s)
                    } else if s.tab == .permissions {
                        ws_permissions(s, confirming, confirming_key, confirming_name)
                    } else if s.tab == .apps {
                        ws_apps(s)
                    } else {
                        ws_emoji(s)
                    }
                }
            }
        }
    }
}

/// The question a change asks before it is made, over the desktop in the sheet's place.
view ws_decision(
    s: device.WorkspaceSettings,
    confirming: State<Text>,
    key: State<Text>,
    subject: State<Text>,
) {
    let d = if confirming == "remove-member" {
        s.people.remove_decision
    } else if confirming == "transfer-ownership" {
        s.people.transfer_decision
    } else if confirming == "remove-role" {
        s.people.role_editor.remove_decision
    } else if confirming == "revoke" {
        s.permissions.revoke_decision
    } else { s.general.delete_decision }
    ui.ModalDialog(
        title: d.title,
        description: d.description,
        open: true,
        primary: d.confirm,
        secondary: d.keep,
        tertiary: if d.review != "" { d.review },
        destructive: true,
    ) {
        on act_primary: ws_confirmed(confirming, key).then(set(confirming, ""))
        on act_secondary: set(confirming, "")
        on act_tertiary: device.review_activity(s).then(set(confirming, ""))
        on dismiss: set(confirming, "")
        ui.Text(subject, role: .caption, secondary: true)
    }
}

/// Make the change the person confirmed.
action ws_confirmed(change: Text, key: Text) (label: "Make the confirmed change") {
    let s = device.workspace_settings
    if change == "remove-member" {
        device.remove_member(s, member: key)
    } else if change == "transfer-ownership" {
        device.transfer_ownership(s, member: key)
    } else if change == "remove-role" {
        device.remove_custom_role(s, role: key)
    } else if change == "revoke" {
        device.revoke(s, grant: key)
    } else if change == "delete-workspace" { device.delete_workspace(s) }
}

/// Hand a changed name to the session, as leaving the field, the tab or the sheet does.
action ws_rename(name: Text) (label: "Rename the workspace") {
    let s = device.workspace_settings
    let typed = name.trim()
    if s.general.can_rename and typed != "" and typed != s.name { device.rename(s, name: typed) }
}

/// The name the field keeps once the person leaves it: what they typed where the workspace takes
/// it, else the workspace's own.
fn ws_kept_name(s: device.WorkspaceSettings, typed: Text) -> Text {
    if s.general.can_rename and typed.trim() != "" {
        return typed.trim()
    }
    return s.name
}

/// Show the tab at `index` in the strip, counted from 0, the name as typed handed over first.
action ws_show_tab(index: Int, name: Text) (label: "Show a tab of workspace settings") {
    ws_rename(name)
    let s = device.workspace_settings
    device.show_tab(s, tab: s.tabs.map(t -> t.key).at(index) ?? "general")
}

/// Close the sheet, the name as typed handed over first.
action ws_close(name: Text) (label: "Close workspace settings") {
    ws_rename(name)
    device.close(device.workspace_settings)
}

/// The General tab: the name, inviting people, the workspace at a glance, the devices it shows
/// on and its place among the person's workspaces, the servers keeping it, and leaving it, last
/// and apart.
view ws_general(
    s: device.WorkspaceSettings,
    name: State<Text>,
    confirming: State<Text>,
    key: State<Text>,
    subject: State<Text>,
) {
    let g = s.general
    state host: Text = ""
    stack(gap: .section) {
        if g.identity.title != "" {
            ui.Section(g.identity.title) {
                ui.Text(g.identity.description, role: .caption, secondary: true)
                ui.TextInput(bind: name, placeholder: g.name_label, read_only: not g.can_rename) {
                    on submit: ws_rename(name).then(set(name, ws_kept_name(s, name)))
                    on blur: ws_rename(name).then(set(name, ws_kept_name(s, name)))
                    // Escape puts back the name the workspace has.
                    on cancel: set(name, s.name)
                }
                if let note = g.rename_note {
                    ui.Text(note, role: .caption, secondary: true)
                }
            }
        }
        if g.invite.title != "" {
            ui.Section(g.invite.title) {
                ui.Text(g.invite.description, role: .caption, secondary: true)
                row(gap: .related, wrap: true) {
                    if g.can_invite {
                        ui.Button(g.invite_label, role: .primary) {
                            on press: device.invite(s)
                        }
                    }
                }
            }
        }
        if g.glance_title != "" {
            ui.Section(g.glance_title) {
                ui.StatGroup {
                    for stat in g.stats {
                        ui.StatTile(stat.label, value: stat.value)
                    }
                }
            }
        }
        if g.devices.title != "" {
            ui.Section(g.devices.title) {
                ui.Text(g.devices.description, role: .caption, secondary: true)
                for d in g.device_rows {
                    ui.ListRow(d.label) {
                        trailing: {
                            ui.Button(d.toggle, toggled: d.shown) {
                                on press: device.toggle_device(s, device: d.key)
                            }
                        }
                    }
                }
                // One device has no order to choose between.
                if g.device_rows.len() > 1 {
                    row(gap: .related, wrap: true) {
                        if g.can_move_earlier {
                            ui.Button(g.move_earlier) {
                                on press: device.move(s, step: -1)
                            }
                        }
                        if g.can_move_later {
                            ui.Button(g.move_later) {
                                on press: device.move(s, step: 1)
                            }
                        }
                    }
                }
            }
        }
        if let servers = g.servers {
            ui.Section(servers.group.title) {
                ui.Text(
                    servers.refused ?? servers.group.description,
                    role: .caption,
                    secondary: true,
                )
                for server in servers.rows {
                    ui.ListRow(server.label, secondary: server.note ?? "") {
                        trailing: {
                            if server.removing {
                                stack(gap: .tight, align: .end) {
                                    ui.Button(
                                        servers.remove_now_label,
                                        role: .destructive,
                                        size: .small,
                                    ) {
                                        on press: device.remove_server(
                                            s,
                                            server: server.key,
                                            now: .some(true),
                                        )
                                    }
                                    ui.Text(
                                        servers.remove_now_note,
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                            } else if not server.here {
                                ui.Button(servers.remove_label, role: .destructive, size: .small) {
                                    on press: device.remove_server(
                                        s,
                                        server: server.key,
                                        now: .none,
                                    )
                                }
                            }
                        }
                    }
                }
                // A workspace this device may not choose the servers of says why, and offers no
                // field that could only be refused.
                if servers.refused == .none {
                    row(gap: .related, align: .start) {
                        ui.TextInput(bind: host, placeholder: servers.host_label) {
                            on submit: ws_add_server(host).then(set(host, ""))
                        }
                        ui.Button(servers.add_label) {
                            on press: ws_add_server(host).then(set(host, ""))
                        }
                    }
                }
            }
        }
        // Leaving stands apart, last and under a rule, where nothing else is reached for on the
        // way to it.
        if g.leave.title != "" or g.delete != .none {
            ui.Section {
                if g.leave.title != "" {
                    ui.ListRow(g.leave.title, secondary: g.leave.description) {
                        trailing: {
                            ui.Button(
                                g.leave_label,
                                enabled: g.leavable,
                                description: g.leave_note ?? "",
                            ) {
                                on press: device.delete(s)
                            }
                        }
                    }
                }
                if let delete = g.delete {
                    ui.ListRow(delete.title, secondary: delete.description) {
                        trailing: {
                            ui.Button(
                                g.delete_label,
                                role: .destructive,
                                enabled: g.delete_note == .none,
                                description: g.delete_note ?? "",
                            ) {
                                on press: set(subject, s.name)
                                    .then(set(key, ""))
                                    .then(
                                        set(confirming, "delete-workspace"),
                                    )
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Have the server whose host line `host` is keep the workspace too: empty asks nothing.
action ws_add_server(host: Text) (label: "Add a server") {
    let line = host.trim()
    if line != "" {
        device.add_server(device.workspace_settings, host: line)
    }
}

/// The People tab: how many share the workspace, then a row per person with their role, Remove,
/// and, for the workspace's owner, Hand over; the workspace's own roles, and the servers holding
/// it.
view ws_people(
    s: device.WorkspaceSettings,
    confirming: State<Text>,
    key: State<Text>,
    subject: State<Text>,
) {
    let p = s.people
    // The custom role being named: its key, or empty for a new one, while its field is up.
    state editing: Bool = false
    state editing_role: Text = ""
    state role_name: Text = ""
    stack(gap: .section) {
        ui.Section(p.count) {
            ui.Text(p.status, role: .caption, secondary: true)
        }
        if p.people.is_empty() {
            ui.EmptyState(p.empty.title, message: p.empty.detail, icon: .shield, inline: true)
        } else {
            ui.Section(p.header) {
                for m in p.people {
                    // The owner may hand the workspace to another member, asking first: it
                    // becomes theirs, and this one keeps only what they grant.
                    let handing = p.may_transfer and not m.you and m.role_key != .some("owner")
                    ui.ListRow(
                        m.name,
                        secondary: if m.details != "" { m.details },
                        badge: if m.you { p.you_tag },
                        value: if m.offers == .nothing { m.role },
                    ) {
                        avatar: {
                            ui.Avatar(name: m.name, identity: m.key)
                        }
                        trailing: {
                            if m.offers != .nothing or handing {
                                row(gap: .related, align: .start, wrap: true) {
                                    if m.offers != .nothing {
                                        ui.MenuButton(m.role) {
                                            for choice in p.roles {
                                                ui.MenuItem(
                                                    choice.label,
                                                    description: choice.allows,
                                                    checked: m.role_key == .some(choice.key),
                                                    disabled: not m.can_manage,
                                                ) {
                                                    on choose: device.set_role(
                                                        s,
                                                        member: m.key,
                                                        role: choice.key,
                                                    )
                                                }
                                            }
                                            for choice in p.custom_roles {
                                                ui.MenuItem(
                                                    choice.label,
                                                    checked: m.additional_roles.contains(
                                                        choice.key,
                                                    ),
                                                    disabled: not m.can_manage,
                                                ) {
                                                    on choose: device.set_custom_role(
                                                        s,
                                                        member: m.key,
                                                        role: choice.key,
                                                        assigned: not m.additional_roles.contains(
                                                            choice.key,
                                                        ),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                    if m.offers == .role_and_remove and m.can_manage {
                                        ui.Button(p.remove, role: .destructive, size: .small) {
                                            on press: set(subject, m.name)
                                                .then(
                                                    set(key, m.key),
                                                )
                                                .then(
                                                    set(confirming, "remove-member"),
                                                )
                                        }
                                    }
                                    if handing {
                                        ui.Button(p.transfer, role: .secondary, size: .small) {
                                            on press: set(subject, m.name)
                                                .then(
                                                    set(key, m.key),
                                                )
                                                .then(
                                                    set(confirming, "transfer-ownership"),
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
        if p.role_editor.manage or not p.custom_roles.is_empty() {
            ui.Section(p.role_editor.title) {
                for role in p.custom_roles {
                    ui.ListRow(role.label) {
                        trailing: {
                            if p.role_editor.manage {
                                row(gap: .related) {
                                    ui.Button(p.role_editor.rename) {
                                        on press: set(role_name, role.label)
                                            .then(
                                                set(editing_role, role.key),
                                            )
                                            .then(
                                                set(editing, true),
                                            )
                                    }
                                    ui.Button(p.remove, role: .destructive) {
                                        on press: set(subject, role.label)
                                            .then(
                                                set(key, role.key),
                                            )
                                            .then(
                                                set(confirming, "remove-role"),
                                            )
                                    }
                                }
                            }
                        }
                    }
                }
                if p.role_editor.manage {
                    ui.Button(p.role_editor.create) {
                        on press: set(role_name, "")
                            .then(set(editing_role, ""))
                            .then(set(editing, true))
                    }
                    if editing {
                        row(gap: .related) {
                            ui.TextInput(
                                bind: role_name,
                                placeholder: p.role_editor.name,
                                autofocus: true,
                            ) {
                                on submit: ws_save_role(editing_role, role_name)
                                    .then(
                                        set(editing, role_name.trim() == ""),
                                    )
                            }
                            ui.Button(p.role_editor.save, role: .primary) {
                                on press: ws_save_role(editing_role, role_name)
                                    .then(
                                        set(editing, role_name.trim() == ""),
                                    )
                            }
                        }
                    }
                }
            }
        }
        if let note = p.note {
            ui.Text(note, role: .caption, secondary: true)
        }
        if not p.holders.is_empty() {
            ui.Section(p.holders_header) {
                for h in p.holders {
                    ui.ListRow(h.name, secondary: h.can_read) {
                        avatar: {
                            ui.Avatar(name: h.name, square: true, glyph: .hard_drive)
                        }
                    }
                }
            }
        }
    }
}

/// Name the custom role `role` (a new one when empty) `name`: a name of nothing asks nothing.
action ws_save_role(role: Text, name: Text) (label: "Save a role") {
    let named = name.trim()
    if named != "" {
        device.save_custom_role(device.workspace_settings, role: role, name: named)
    }
}

/// The Agents tab: the agents admitted to the workspace, each with what it may do and the way to
/// review or take that back; or, while one is reviewed, what it may do app by app.
view ws_agents(s: device.WorkspaceSettings) {
    let a = s.agents
    state creating: Bool = false
    state new_agent: Text = ""
    state new_model: Text = ""
    if let review = a.review {
        ws_review(s, review)
    } else {
        stack(gap: .section) {
            if let working = a.working {
                ui.Spinner(label: working, beside: .caption)
            }
            // With no agents the empty state is the tab's whole introduction.
            if not a.agents.is_empty() {
                ui.ListRow(
                    a.intro.title,
                    secondary: a.intro.help,
                    icon: .sparkles,
                    badge: a.intro.authority,
                )
            }
            if a.manage and not creating {
                row(gap: .related) {
                    ui.Button(a.add, role: .primary, icon: .plus) {
                        on press: set(creating, true)
                    }
                }
            } else if a.manage {
                ui.Section(a.add) {
                    ui.TextInput(bind: new_agent, placeholder: a.name, autofocus: true) {
                        on submit: ws_add_agent(new_agent, new_model)
                            .then(set(creating, new_agent.trim() == ""))
                            .then(
                                set(new_agent, if new_agent.trim() == "" { new_agent } else { "" }),
                            )
                    }
                    if not a.models.is_empty() {
                        ui.ListRow(a.model) {
                            trailing: {
                                ui.Dropdown(
                                    bind: new_model,
                                    options: a.models.map(m -> m.label),
                                    values: a.models.map(m -> m.key),
                                    placeholder: a.model_default,
                                    caption: a.model,
                                )
                            }
                        }
                    }
                    // The form's answers last, at its end: Create at the right, Cancel beside it.
                    row(gap: .related, distribute: .end) {
                        ui.Button(a.cancel) {
                            on press: set(new_agent, "")
                                .then(set(new_model, ""))
                                .then(set(creating, false))
                        }
                        ui.Button(a.create, role: .primary) {
                            on press: ws_add_agent(new_agent, new_model)
                                .then(
                                    set(creating, new_agent.trim() == ""),
                                )
                                .then(
                                    set(
                                        new_agent,
                                        if new_agent.trim() == "" { new_agent } else { "" },
                                    ),
                                )
                        }
                    }
                }
            }
            if a.agents.is_empty() {
                ui.EmptyState(a.empty.title, message: a.empty.detail, icon: .sparkles, inline: true)
            } else {
                ui.Section(a.header) {
                    for agent in a.agents {
                        ui.ListRow(
                            agent.name,
                            secondary: agent.status,
                            note: if agent.spend != "" { agent.spend },
                            value: if agent.model != "" { agent.model },
                        ) {
                            avatar: {
                                ui.Avatar(name: agent.name, identity: agent.key)
                            }
                            trailing: {
                                row(gap: .related, wrap: true) {
                                    // Anyone in the workspace may see what an agent may do.
                                    ui.Button(a.review_label, size: .small) {
                                        on press: device.review_agent(s, agent: agent.key)
                                    }
                                    if a.manage {
                                        ui.Button(
                                            a.retire_label,
                                            role: .destructive,
                                            size: .small,
                                        ) {
                                            on press: device.remove_agent(s, agent: agent.key)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let note = a.footnote {
                ui.Text(note, role: .caption, secondary: true)
            }
        }
    }
}

/// Make an agent called `name`, planning with `model`: a press with no name asks nothing.
action ws_add_agent(name: Text, model: Text) (label: "Add an agent") {
    let named = name.trim()
    if named != "" {
        device.add_agent(device.workspace_settings, name: named, model: model)
    }
}

/// One agent's review in the roster's place: Back, then each app's answers, its model, what it
/// may spend and the actions always allowed without asking.
view ws_review(s: device.WorkspaceSettings, r: device.AgentReview) {
    state limit: Text = ""
    stack(gap: .section) {
        row(gap: .related, align: .start) {
            ui.Button(r.back, icon: .chevron_left) {
                on press: device.end_review(s)
            }
        }
        if let working = s.agents.working {
            ui.Spinner(label: working, beside: .caption)
        }
        ui.ListRow(r.name, secondary: r.status, badge: r.tag) {
            avatar: {
                ui.Avatar(name: r.name, identity: r.agent)
            }
            trailing: {
                if r.can_retire {
                    ui.Button(r.retire, role: .destructive, size: .small) {
                        on press: device.remove_agent(s, agent: r.agent)
                    }
                }
            }
        }
        ui.Text(r.note, role: .caption, secondary: true)
        for scoped in r.apps {
            stack(gap: .related) {
                ui.ListRow(
                    scoped.label,
                    icon: scoped.icon,
                    badge: if scoped.customised { r.custom },
                ) {
                    trailing: {
                        if scoped.customised and r.editable {
                            ui.Button(r.reset, size: .small) {
                                on press: device.reset_agent_app(
                                    s,
                                    agent: r.agent,
                                    scope: scoped.scope,
                                )
                            }
                        }
                    }
                }
                for line in scoped.kinds {
                    ui.ListRow(line.label, secondary: line.caption) {
                        trailing: {
                            if r.editable {
                                ui.ToggleGroup(label: "{scoped.label} {line.label}") {
                                    for choice in line.choices {
                                        ui.Segment(
                                            choice.label,
                                            chosen: choice.key == line.answer,
                                        ) {
                                            on press: device.set_agent_answer(
                                                s,
                                                agent: r.agent,
                                                scope: scoped.scope,
                                                kind: line.kind,
                                                answer: choice.key,
                                            )
                                        }
                                    }
                                }
                            } else {
                                // Who may not change the answers reads them.
                                ui.Text(
                                    line.choices.find(c -> c.key == line.answer)?.label ?? "",
                                    secondary: true,
                                )
                            }
                        }
                    }
                }
            }
        }
        if let models = r.models {
            stack(gap: .related) {
                ui.ListRow(models.title, value: models.summary)
                if let note = models.note {
                    ui.Text(note, role: .caption, secondary: true)
                }
                for choice in models.choices {
                    ui.ListRow(
                        choice.label,
                        meta: if choice.in_use { r.in_use },
                        meta_tone: .success,
                    ) {
                        trailing: {
                            if not choice.in_use and models.can_choose {
                                ui.Button(r.use_model, size: .small) {
                                    on press: device.set_agent_model(
                                        s,
                                        agent: r.agent,
                                        model: choice.key,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        if let l = r.limit {
            stack(gap: .related) {
                ui.ListRow(l.title, meta: l.today, value: l.summary)
                ui.Text(l.note, role: .caption, secondary: true)
                if l.can_choose {
                    row(gap: .related, align: .center) {
                        ui.TextInput(bind: limit, placeholder: l.placeholder) {
                            on submit: device
                                .set_agent_spend_limit(
                                    s,
                                    agent: r.agent,
                                    dollars: limit.trim(),
                                )
                                .then(set(limit, ""))
                        }
                        ui.Button(l.set, size: .small) {
                            on press: device
                                .set_agent_spend_limit(
                                    s,
                                    agent: r.agent,
                                    dollars: limit.trim(),
                                )
                                .then(set(limit, ""))
                        }
                    }
                }
            }
        }
        if not r.exceptions.is_empty() {
            ui.Section(r.exceptions_title) {
                for e in r.exceptions {
                    ui.ListRow(e.label) {
                        trailing: {
                            if r.editable {
                                ui.Button(r.stop, size: .small) {
                                    on press: device.set_agent_answer(
                                        s,
                                        agent: r.agent,
                                        scope: e.scope,
                                        kind: e.kind,
                                        answer: "",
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

/// The Privacy & Security tab: what the workspace lets its people, agents and apps do beyond
/// their roles, grouped by who holds it, each with its Revoke, and a composer giving one more.
view ws_permissions(
    s: device.WorkspaceSettings,
    confirming: State<Text>,
    key: State<Text>,
    subject: State<Text>,
) {
    let p = s.permissions
    stack(gap: .section) {
        if p.intro.title != "" {
            ui.ListRow(
                p.intro.title,
                secondary: p.intro.help,
                icon: .shield,
                badge: p.intro.authority,
            )
            // Who may not give permissions sees what is given.
            if p.manage {
                // The dispatch asks for this privileged change without a press
                // anchor. Its usual banner is behind this sheet. Show the same
                // question here until it is answered, in place of another Grant.
                let current = layout.workspaces.find(w -> w.current)?.key ?? ""
                let grant = waiting()
                    .find(
                        q -> current != ""
                            and q.asked?.workspace == current
                            and q.asked?.action == "session.services#grant"
                            and q.asked?.by?.device != .none
                            and q.asked?.pressed == .none
                            and answered_here(q),
                    )
                if let pending = grant {
                    asked_card(pending)
                } else {
                    ws_composer(s)
                }
            }
        }
        if let documents = p.documents {
            ws_document_access(s, documents)
        }
        if p.sections.is_empty() and p.empty.title != "" {
            ui.EmptyState(p.empty.title, message: p.empty.detail, icon: .shield, inline: true)
        }
        for holders in p.sections {
            ui.Section(holders.title) {
                for given in holders.permissions {
                    ui.ListRow(given.holder, secondary: given.detail, value: given.expiry) {
                        trailing: {
                            if p.manage {
                                ui.Button(p.revoke, role: .destructive, size: .small) {
                                    on press: set(subject, given.holder)
                                        .then(
                                            set(key, given.key),
                                        )
                                        .then(
                                            set(confirming, "revoke"),
                                        )
                                }
                            }
                        }
                    }
                }
            }
        }
        if let note = p.footnote {
            ui.Text(note, role: .caption, secondary: true)
        }
    }
}

/// Who, what and for how long, then Grant. The choices are the sheet's own until the person
/// grants; the grant names all three, so whoever asks for it says exactly what it gives.
view ws_composer(s: device.WorkspaceSettings) {
    let p = s.permissions
    let c = p.composer
    // Who and what, first in the session's order until the person picks.
    state who: Text = device.workspace_settings.permissions.composer.subjects.first()?.key ?? ""
    state what: Text = device.workspace_settings.permissions.composer.permissions.first()?.key ?? ""
    state expiry: Text = ""
    // The day an `until` permission ends, and the time of that day.
    state day: Option<Time> = .none
    state at: Option<Time> = .none
    let subject = c.subjects.find(x -> x.key == who) ?? c.subjects.first()
    let permission = c.permissions.find(x -> x.key == what) ?? c.permissions.first()
    let lasts = if expiry == "" { c.expiries.first()?.key ?? "" } else { expiry }
    ui.Section(c.header) {
        if subject == .none {
            ui.Text(c.nobody, role: .caption, secondary: true)
        }
        row(gap: .related, align: .start, wrap: true) {
            if let chosen = subject {
                ui.Dropdown(
                    bind: who,
                    options: c.subjects.map(x -> x.label),
                    values: c.subjects.map(x -> x.key),
                    caption: if chosen.key.starts_with("agent:") { c.who_agent } else { c.who },
                )
            }
            if let chosen = permission {
                ui.Dropdown(
                    bind: what,
                    options: c.permissions.map(x -> x.label),
                    values: c.permissions.map(x -> x.key),
                    caption: c.what,
                )
            }
        }
        ui.Text(c.how_long, role: .caption, secondary: true)
        ui.ToggleGroup(label: c.how_long) {
            for choice in c.expiries {
                ui.Segment(choice.label, chosen: choice.key == lasts) {
                    on press: set(expiry, choice.key)
                }
            }
        }
        if lasts == "until" {
            row(gap: .related, align: .center, wrap: true) {
                ui.DateField(label: c.until_day, optional: true) {
                    on change(picked: Time): set(day, .some(picked))
                }
                ui.TimePicker(bind: at, label: c.until_time, step: 15)
            }
        }
        row(gap: .related) {
            ui.Button(c.grant, role: .primary) {
                on press: ws_grant(subject?.key ?? "", permission?.key ?? "", lasts, day, at)
            }
        }
    }
}

/// Give `subject` the permission `permission`, for as long as `lasts` says: an `until` one ends
/// on `day` at the time of day `at`, and is given once both are picked and still ahead.
action ws_grant(
    subject: Text,
    permission: Text,
    lasts: Text,
    day: Option<Time>,
    at: Option<Time>,
) uses time (label: "Give a permission") {
    require device.workspace_settings.permissions.manage "Only the people who manage the workspace's permissions give them"
    require subject != "" and permission != "" "Choose who it is for and what it allows"
    require lasts != "until" or ws_ends(day, at, now) != .none "Pick a day and a time still ahead for it to end"
    device.grant(
        device.workspace_settings,
        subject: subject,
        permission: permission,
        until: if lasts == "until" { ws_ends(day, at, now) } else { .none },
    )
}

/// The moment a permission picked to end on `day` at the time of day `at` ends, in Unix
/// milliseconds: none until both are picked, and none for one already past at `moment`.
fn ws_ends(day: Option<Time>, at: Option<Time>, moment: Time) -> Option<Int> {
    if let d = day, t = at {
        // The picked day, at the picked time of day.
        let ends = d + (t.time_of_day() - d.time_of_day())
        if ends > moment {
            if let epoch = Time.from_wall("UTC", "1970-01-01T00:00:00") {
                return .some((ends - epoch).seconds() * 1000)
            }
        }
    }
    return .none
}

/// Who may view or change one of the workspace's documents: the document, who, and how much.
view ws_document_access(s: device.WorkspaceSettings, documents: device.DocumentAccess) {
    // The document and whose access to it, first in the session's order until the person picks.
    state at: Text = ws_document_key(documents.documents.first())
    state who: Text = documents.recipients.first()?.key ?? ""
    let shown = documents.documents.find(d -> "{d.app}/{d.document}" == at)
        ?? documents.documents.first()
    ui.Section(documents.title) {
        if let d = shown {
            let recipient = documents.recipients.find(x -> x.key == who)
                ?? documents.recipients.first()
            if let r = recipient {
                let saved = d.rules.find(x -> x.who == r.key)?.access ?? ""
                let level = documents.levels.find(x -> x.key == saved) ?? documents.levels.first()
                ui.Dropdown(
                    bind: at,
                    options: documents.documents.map(x -> x.label),
                    values: documents.documents.map(x -> "{x.app}/{x.document}"),
                    caption: documents.document_label,
                )
                if let l = level {
                    row(gap: .related, align: .start, wrap: true) {
                        ui.Dropdown(
                            bind: who,
                            options: documents.recipients.map(x -> x.label),
                            values: documents.recipients.map(x -> x.key),
                            caption: s.permissions.composer.who,
                        )
                        // A level chosen is the rule: it applies as it is picked.
                        stack(gap: .tight) {
                            ui.Text(documents.access_label, role: .caption, secondary: true)
                            ui.MenuButton(l.label) {
                                for choice in documents.levels {
                                    ui.MenuItem(choice.label, checked: choice.key == l.key) {
                                        on choose: device.set_document_access(
                                            s,
                                            who: r.key,
                                            app: d.app,
                                            document: d.document,
                                            access: choice.key,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            ui.Text(documents.empty, role: .caption, secondary: true)
        }
    }
}

/// How the document access pane names `document` among its choices: its app and its own name.
fn ws_document_key(document: Option<device.Document>) -> Text {
    if let d = document {
        return "{d.app}/{d.document}"
    }
    return ""
}

/// The Apps & Files tab: which app opens each kind of file and link here, the workspace's choice
/// and the person's own, each a button moving to the next app that can open it.
view ws_apps(s: device.WorkspaceSettings) {
    let a = s.apps
    stack(gap: .section) {
        ui.ListRow(
            a.intro.title,
            secondary: a.intro.help,
            icon: .layout_grid,
            badge: a.intro.authority,
        )
        if a.rows.is_empty() {
            ui.EmptyState(a.empty.title, message: a.empty.detail, icon: .layout_grid, inline: true)
        } else {
            ui.Section(a.header) {
                for kind in a.rows {
                    ui.ListRow(kind.label) {
                        trailing: {
                            row(gap: .related, wrap: true) {
                                stack(gap: .tight) {
                                    ui.Text(a.workspace_choice, role: .caption, secondary: true)
                                    if a.manage {
                                        ui.Button(
                                            kind.workspace,
                                            accessible_name: "{kind.label}, {a.workspace_choice}: {kind.workspace}",
                                            size: .small,
                                        ) {
                                            on press: device.next_workspace_default(
                                                s,
                                                resource: kind.resource,
                                            )
                                        }
                                    } else {
                                        ui.Text(kind.workspace)
                                    }
                                }
                                stack(gap: .tight) {
                                    ui.Text(a.your_choice, role: .caption, secondary: true)
                                    ui.Button(
                                        kind.yours,
                                        accessible_name: "{kind.label}, {a.your_choice}: {kind.yours}",
                                        size: .small,
                                    ) {
                                        on press: device.next_personal_default(
                                            s,
                                            resource: kind.resource,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let note = a.footnote {
            ui.Text(note, role: .caption, secondary: true)
        }
    }
}

/// The Emoji tab: the workspace's own emoji, each with who added it, and Add emoji.
view ws_emoji(s: device.WorkspaceSettings) {
    let e = s.emoji
    stack(gap: .section) {
        ui.ListRow(e.count, secondary: e.help, icon: .smile)
        if e.can_add {
            row(gap: .related) {
                ui.Button(e.add, icon: .smile_plus) {
                    on press: device.add_emoji(s)
                }
            }
        }
        if let notice = e.notice {
            ui.Banner(notice.title, message: notice.detail, kind: .error) {
                on dismiss: device.dismiss_emoji_notice(s)
            }
        }
        if e.emoji.is_empty() {
            ui.EmptyState(e.empty.title, message: e.empty.detail, icon: .smile, inline: true)
        } else {
            ui.Section {
                for emoji in e.emoji {
                    ui.ListRow(":{emoji.name}:", secondary: emoji.added_by) {
                        avatar: {
                            if let picture = emoji.picture {
                                ui.Avatar(name: ":{emoji.name}:", picture: picture, square: true)
                            } else {
                                ui.Avatar(name: ":{emoji.name}:", square: true, glyph: .smile)
                            }
                        }
                        trailing: {
                            if let remove = emoji.remove {
                                ui.Button(
                                    remove,
                                    icon: .trash_2,
                                    icon_only: true,
                                    role: .plain,
                                    size: .small,
                                ) {
                                    on press: device.remove_emoji(s, name: emoji.name)
                                }
                            }
                        }
                    }
                }
            }
        }
        if let note = e.footnote {
            ui.Text(note, role: .caption, secondary: true)
        }
    }
}
