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
