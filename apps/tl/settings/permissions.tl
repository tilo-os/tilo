/// What the devices of this machine are doing with the person's privacy, and what the workspaces
/// let their apps reach beyond their own documents.
///
/// The device's side is the session's own reading (`device.privacy`): whether the camera, the
/// microphone, the screen and the location are here, whether a switch blocks them, which
/// application uses one now, and every answer the person gave about the devices of theirs, on
/// whichever of their devices the answer stands. The workspace's side is the grants its own
/// Permissions tab lists (`workspace.access`), read here and changed there.
view permissions_pane() {
    state confirming_revoke: Bool = false
    state revoke_id: Text = ""
    state revoke_holder: Text = ""
    state revoke_workspace: Text = ""
    let p = device.privacy
    let access = workspace.access
    ui.Section("This device") {
        ui.Text(
            "These permissions belong to this device. They do not change what another workspace allows.",
            role: .caption,
            secondary: true,
        )
        if p.capabilities.is_empty() {
            ui.Text(
                "This device's privacy can't be read here, so these are unknown rather than unused.",
                role: .caption,
                secondary: true,
            )
        }
        for posture in p.capabilities {
            ui.ListRow(
                capability_title(posture.capability),
                secondary: posture_words(posture),
                icon: if posture.capability == .camera {
                    .camera
                } else if posture.capability == .microphone {
                    .mic
                } else if posture.capability == .screen {
                    .monitor
                } else if posture.capability == .location { .map_pin } else { .keyboard },
            ) {
                trailing: {
                    row(gap: .tight, align: .center, wrap: true) {
                        if blocked(posture) {
                            ui.Chip("Blocked", tone: .warning)
                        }
                        for used in posture.in_use {
                            ui.Chip("In use by {used.name}", tone: .warning)
                        }
                        if posture.watched and posture.in_use.is_empty() {
                            ui.Chip("Not in use", tone: .neutral)
                        }
                    }
                }
            }
        }
    }
    ui.Section("Your answers") {
        ui.Text(
            "What you answered when an application asked for the camera, the microphone, the screen or the keyboard and pointer, or to run its own native program or open your own shell, or a program asked to act as you. An answer holds only on the device it names.",
            role: .caption,
            secondary: true,
        )
        if p.answers.is_empty() {
            ui.Text("No application has a lasting answer on any of your devices.", role: .caption)
        }
        for answered in p.answers {
            ui.ListRow(
                answered.name,
                secondary: answer_words(answered),
                icon: if answered.capability == .camera {
                    .camera
                } else if answered.capability == .microphone {
                    .mic
                } else if answered.capability == .screen {
                    .monitor
                } else if answered.capability == .location {
                    .map_pin
                } else if answered.capability == .api or answered.capability == .host-shell {
                    .terminal
                } else if answered.capability == .native { .cpu } else { .keyboard },
            ) {
                trailing: {
                    row(gap: .tight, align: .center, wrap: true) {
                        if answered.allowed {
                            ui.Chip("Allowed", tone: .neutral)
                        } else {
                            ui.Chip("Refused", tone: .warning)
                        }
                        ui.Button("Take back", size: .small, role: .plain) {
                            on press: answered.forget()
                        }
                    }
                }
            }
        }
    }
    ui.Section("Saved passwords and keys") {
        if let saved = p.secrets {
            ui.Text(
                "Applications that stored or read saved passwords and keys on this device. Stopping one denies it all saved secrets; its own items stay until you forget it.",
                role: .caption,
                secondary: true,
            )
            if saved.read_error != .none {
                ui.Text(
                    "The saved-secrets service can't be reached, so its applications can't be listed.",
                    role: .caption,
                    secondary: true,
                )
            } else if saved.apps.is_empty() {
                ui.Text("No application has used saved passwords or keys yet.", role: .caption)
            }
            for stored in saved.apps {
                ui.ListRow(stored.name, secondary: secret_words(stored), icon: .key) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            if stored.allowed {
                                ui.Chip("Allowed", tone: .neutral)
                            } else {
                                ui.Chip("Refused", tone: .warning)
                            }
                            ui.Button(
                                if stored.allowed { "Stop" } else { "Allow" },
                                size: .small,
                                role: .plain,
                            ) {
                                on press: p.set_secrets_access(
                                    app: stored.app,
                                    allowed: not stored.allowed,
                                )
                            }
                            ui.Button("Forget", icon: .trash, size: .small, role: .destructive) {
                                on press: p.forget_secrets(app: stored.app)
                            }
                        }
                    }
                }
            }
        } else {
            ui.Text(
                "The applications that use saved passwords and keys can't be read here.",
                role: .caption,
                secondary: true,
            )
        }
    }
    ui.Section("Device protection") {
        if let protected = p.security {
            ui.Text(
                "What protects this device itself. These belong to the machine, and not to any workspace.",
                role: .caption,
                secondary: true,
            )
            ui.ListRow(
                "Disk encryption",
                secondary: protection_words(protected.disk_encryption, true),
                icon: .hard_drive,
            )
            ui.ListRow(
                "Secure Boot",
                secondary: protection_words(protected.secure_boot, false),
                icon: .shield,
            )
            ui.ListRow("Firewall", secondary: firewall_words(protected), icon: .shield)
        } else {
            ui.Text(
                "What protects this device itself can't be read here.",
                role: .caption,
                secondary: true,
            )
        }
    }
    ui.Section("Workspace access") {
        ui.Text(
            "What the workspaces here give their apps, people and agents beyond their own documents. Changing one belongs to the workspace itself, under its permissions.",
            role: .caption,
            secondary: true,
        )
        if not access.known {
            ui.Text(
                "Workspace access can't be checked, so it is unknown what the workspaces gave. Try again once the desktop has finished starting.",
                role: .caption,
                secondary: true,
            )
        } else if access.workspaces.is_empty() {
            ui.Text("No workspace here gives anything beyond its own documents.", role: .caption)
        }
        let active_workspace = if let gov = access.governance { gov.workspace } else { "" }
        for granted_in in access.workspaces {
            ui.Text(
                if granted_in.name == "" { "This workspace" } else { granted_in.name },
                role: .label,
            )
            let is_active_workspace = active_workspace == "" or granted_in.id == active_workspace
            for grant in granted_in.grants {
                ui.ListRow(grant.holder, secondary: grant.allows, icon: .shield) {
                    trailing: {
                        row(gap: .tight, align: .center, wrap: true) {
                            ui.Text(grant.expiry, role: .caption, secondary: true)
                            if grant.granted_by != "" {
                                ui.Text(
                                    "Given by {grant.granted_by}",
                                    role: .caption,
                                    secondary: true,
                                )
                            }
                            ui.Chip(grant.section, tone: .neutral)
                            if grant.can_revoke and is_active_workspace {
                                ui.Button("Take back", size: .small, role: .destructive) {
                                    on press: set(revoke_id, grant.id)
                                        .then(
                                            set(revoke_holder, grant.holder),
                                        )
                                        .then(
                                            set(revoke_workspace, granted_in.id),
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
        }
        let revoke_matches_workspace = access.known
            and revoke_workspace != ""
            and (active_workspace == "" or revoke_workspace == active_workspace)
            and access.workspaces.any(
                w -> w.id == revoke_workspace
                    and w.grants.any(g -> g.id == revoke_id and g.can_revoke),
            )
        ui.ModalDialog(
            title: "Take back this permission?",
            description: "It stops applying at once. Review its activity first if you are unsure.",
            secondary: "Keep permission",
            tertiary: "Review activity first",
            primary: "Take back permission",
            destructive: true,
            open: confirming_revoke and revoke_matches_workspace,
        ) {
            on act_primary: {
                if revoke_matches_workspace {
                    workspace.access
                        .revoke(id: revoke_id)
                        .then(set(confirming_revoke, false))
                        .then(set(revoke_workspace, ""))
                } else {
                    set(confirming_revoke, false).then(set(revoke_workspace, ""))
                }
            }
            on act_secondary: set(confirming_revoke, false).then(set(revoke_workspace, ""))
            on act_tertiary: workspace.access
                .review_activity()
                .then(set(confirming_revoke, false))
                .then(set(revoke_workspace, ""))
            on dismiss: set(confirming_revoke, false).then(set(revoke_workspace, ""))
            ui.Text(revoke_holder, role: .caption, secondary: true)
        }
    }
}

/// What a device of this machine is called.
fn capability_title(capability: device.Capability) -> Text {
    match capability {
        .camera => "Camera",
        .microphone => "Microphone",
        .screen => "Screen",
        .location => "Location",
        .input => "Keyboard and pointer",
        .system-audio => "Sound the machine plays",
        .api => "Acting as you",
        .native => "Its own native program, with the graphics card",
        .host-shell => "Your own shell",
    }
}

/// Whether a device is blocked by a switch, as the reading says.
fn blocked(posture: device.Posture) -> Bool {
    posture.switch == .hardware-blocked or posture.switch == .software-blocked
}

/// What a device's own state is, in a line: whether the machine has it, what blocks it, and what
/// uses it.
fn posture_words(posture: device.Posture) -> Text {
    let uses = posture.in_use.len()
    if not posture.present {
        if posture.capability == .location {
            "This machine can't tell where it is"
        } else { "Not on this device" }
    } else if posture.switch == .hardware-blocked {
        "Blocked by a switch on the device itself"
    } else if posture.switch == .software-blocked {
        "Blocked in software"
    } else if posture.capability == .microphone and posture.mute_known {
        if posture.muted { "Muted" } else { "Not muted" }
    } else if posture.capability == .location {
        "The system asks you each time an application wants it, so this list cannot say who uses it"
    } else if not posture.watched {
        "This desktop cannot say which application uses it"
    } else if uses == 0 {
        "No application is using it now"
    } else if uses == 1 {
        "One application is using it now"
    } else { "{uses} applications are using it now" }
}

/// One answer the person gave, said plainly: what it allows or refuses, on which device, and for
/// how long.
fn answer_words(answered: device.Answer) -> Text {
    let what = if answered.allowed {
        capability_title(answered.capability)
    } else {
        match answered.capability {
            .camera => "May not use the camera",
            .microphone => "May not use the microphone",
            .screen => "May not use the screen",
            .location => "May not use the location",
            .input => "May not use the keyboard and pointer",
            .system-audio => "May not use the sound the machine plays",
            .api => "May not act as you",
            .native => "May not run its own native program",
            .host-shell => "May not open your own shell",
        }
    }
    let where = if answered.this_device {
        "on this device"
    } else if answered.device == "" { "on another of your devices" } else { "on {answered.device}" }
    "{what}, {where} · {standing_words(answered)}"
}

/// How long an answer stands, as the reading says it.
fn standing_words(answered: device.Answer) -> Text {
    if answered.standing == .until-revoked {
        "until you take it back"
    } else if answered.standing == .session {
        "until this session ends"
    } else if answered.standing == .once {
        "for one use"
    } else if answered.until_unix_ms > 0 {
        "until {moment_text(answered.until_unix_ms / 1000)}"
    } else { "until it lapses" }
}

/// The instant a count of Unix seconds names, as a clock reads it.
fn moment_text(at: Int) -> Text {
    (Time("1970-01-01T00:00:00Z") + Duration(at)).clock()
}

/// What an application of the saved secrets keeps and how often it used them.
fn secret_words(stored: device.SecretApp) -> Text {
    "{stored.items} saved, used {stored.uses} times"
}

/// Whether a protection of this device is on, in the words the row reads it by: a disk is
/// encrypted or not, and firmware verifies what it boots or not.
fn protection_words(state: device.Protection, disk: Bool) -> Text {
    if state == .on {
        if disk { "Encrypted" } else { "Enabled" }
    } else if state == .off {
        if disk { "Not encrypted" } else { "Disabled" }
    } else { "This device can't say" }
}

/// The firewall in force on this device, or why it could not be read.
fn firewall_words(security: device.Security) -> Text {
    if security.firewall == .firewalld {
        "Active, firewalld"
    } else if security.firewall == .nftables {
        "Active, nftables"
    } else if security.firewall == .off {
        "Not active"
    } else if let why = security.firewall_error {
        "Can't read the firewall state: {why}"
    } else { "Can't read the firewall state" }
}
