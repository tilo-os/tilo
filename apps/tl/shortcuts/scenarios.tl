// What the screenshots and the layout check stand on: a shortcut being written, and one saved.
scenario "a shortcut being written" -> Workbench {
    let d = workbench.drafts.insert(Draft(name: "Morning tidy"))
    d.shortcut_id = "morning-tidy"
    d.program.inputs.insert(Input(name: "folder", ty: .text, description: "Which folder to tidy"))
    let write = d.program.steps.insert(
        Step(
            step_id: "write",
            head: .invoke,
            app_id: "so.tilo.notes",
            action_kind: "notes.note",
            action_name: "write",
            action_label: "Write in a note",
            resource_label: "Note",
            target: "notes.note:1",
        ),
    )
    write.params.insert(
        Param(name: "body", ty: "text", required: true, description: "What to write"),
    )
    let body = write.args.insert(Arg(name: "body", ty: "text", pick: .literal))
    body.value.kind = .literal
    body.value.literal = "Good morning"
    let when = d.program.steps.insert(Step(step_id: "when", head: .branch))
    let condition = when.slots.insert(Slot(name: "condition", ty: "bool", pick: .choice))
    condition.value.kind = .input
    condition.value.name = "folder"
    when.condition.left.kind = .input
    when.condition.left.name = "folder"
    let ask = d.program.steps.insert(
        Step(step_id: "say", head: .ask, parent: .some(when), branch: .then),
    )
    ask.ask_description = "What should it say?"
    let quiet = d.program.steps.insert(
        Step(step_id: "quiet", head: .set, parent: .some(when), branch: .otherwise),
    )
    let value = quiet.slots.insert(Slot(name: "value", ty: "text", pick: .literal))
    value.value.kind = .literal
    value.value.literal = "nothing"
    d.program.triggers.insert(
        Trigger(kind: .schedule_day, hour: 8.0, minute: 0.0, weekdays: ["monday", "friday"]),
    )
    d.grants.insert(Grant(label: "Write in Note", kind: "changes something"))
    d.problems.insert(Problem(path: "1", message: "What to write needs a value"))
    workbench.notice = "Saved “Morning tidy”"
    workbench
}

scenario "a saved shortcut" -> Workbench {
    let s = workbench.shortcuts.insert(Shortcut(shortcut_id: "tidy", name: "Tidy notes"))
    s.program.inputs.insert(
        Input(name: "folder", ty: .text, description: "Which folder", value: "~/notes"),
    )
    let list = s.program.steps.insert(
        Step(step_id: "list", head: .invoke, app_id: "so.tilo.files", action_name: "list"),
    )
    list.action_label = "List a folder"
    let made = workbench.suggested.insert(Suggested(name: "Morning digest"))
    let first = made.program.steps.insert(
        Step(step_id: "list", head: .invoke, app_id: "so.tilo.files", action_name: "list"),
    )
    first.action_label = "List a folder"
    made.changes = ["Step 1 changes"]
    made.problems = ["2: it needs a value"]
    workbench
}

// A saved shortcut whose newest firing waits: the person stopped their work on every device that
// would run it, and the shortcut's last run says so, with where they turn it back on.
scenario "a saved shortcut waiting for a device" -> Workbench {
    let s = workbench.shortcuts.insert(Shortcut(shortcut_id: "tidy", name: "Tidy notes"))
    let list = s.program.steps.insert(
        Step(step_id: "list", head: .invoke, app_id: "so.tilo.files", action_name: "list"),
    )
    list.action_label = "List a folder"
    s.program.triggers.insert(Trigger(kind: .schedule_day, hour: 8.0, minute: 0.0))
    // This device is the one they stopped their work on: the run's row turns it back on here.
    stage(
        device.devices,
        device.Devices(
            devices: [
                device.PersonalDeviceView(
                    id: "0101010101010101010101010101010101010101010101010101010101010101",
                    label: "Ada's laptop",
                    online: true,
                    nearby: false,
                    local: true,
                    display: true,
                    wakeable: false,
                    audio_output: true,
                    displays: [],
                    seen_ms: 1760003600000,
                    storage: [],
                ),
            ],
            access: [
                device.AccessKey(
                    id: "0101010101010101010101010101010101010101010101010101010101010101",
                    label: "Ada's laptop",
                    kind: .device,
                    agent: "",
                    current: true,
                    revoked: false,
                    online: true,
                    nearby: false,
                    fingerprint: "AA BB CC DD EE FF",
                    issued_ms: .some(1760000000000),
                    expires_ms: .none,
                    last_active_ms: .some(1760003600000),
                    workspace: "",
                    runs_work: false,
                    offers_compute: false,
                    keeps: [],
                ),
            ],
            playing: .none,
            chosen: .none,
            sounds: [],
            routes: [],
            asks: [],
            signed_in: true,
            workspaces: [],
            workspace: "",
            picked: true,
            waiting: false,
            held_back: "",
            refused: "",
            connection: .none,
            remote: [],
        ),
    )
    stage(
        [
            invocations.Invocation(
                id: .some("6f0d7c1e-3b1a-4a52-9d5e-0c2f9b7a4e11"),
                by: invocations.By(name: "Ada Lovelace", kind: "person"),
                origin: .some(invocations.Origin(kind: "shortcuts.shortcut", id: "tidy")),
                action: .some("so.tilo.shortcuts#run"),
                status: .waiting,
                waiting_reason: .some(.no_allowed_device),
                started_ms: 1795500600000,
                changes: 0,
                undone: 0,
                undoable: false,
                recorded: false,
                remembered: true,
            ),
        ],
    )
    workbench
}
