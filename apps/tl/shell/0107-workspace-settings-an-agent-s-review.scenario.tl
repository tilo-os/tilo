/// Workspace settings reviewing the agent Analyst: what it may do in Notes, its model and what it
/// may spend.
scenario "workspace settings, an agent's review" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(
        device.workspace_settings,
        staged_ws_as(
            .agents,
            "Owner",
            true,
            .none,
            .some(
                device.AgentReview(
                    agent: "analyst",
                    name: "Analyst",
                    status: "Added by you",
                    back: "Agents",
                    note: "In apps, outside effects ask you first or are denied.",
                    editable: true,
                    can_retire: true,
                    retire: "Remove",
                    reset: "Use defaults",
                    custom: "Set here",
                    apps: [
                        device.AccessApp(
                            icon: "notebook",
                            scope: "app:so.tilo.notes",
                            label: "Notes",
                            customised: true,
                            kinds: [
                                device.KindLine(
                                    kind: "change",
                                    label: "Changes",
                                    answer: "ask",
                                    choices: [
                                        device.AgentAnswer(key: "allow", label: "Allow"),
                                        device.AgentAnswer(key: "ask", label: "Ask first"),
                                        device.AgentAnswer(key: "deny", label: "Deny"),
                                    ],
                                ),
                                device.KindLine(
                                    kind: "outside",
                                    label: "Outside effects",
                                    answer: "deny",
                                    choices: [
                                        device.AgentAnswer(key: "ask", label: "Ask first"),
                                        device.AgentAnswer(key: "deny", label: "Deny"),
                                    ],
                                ),
                            ],
                        ),
                    ],
                    models: .some(
                        device.Models(
                            title: "Model",
                            summary: "Sonnet from Anthropic",
                            choices: [
                                device.ModelChoice(
                                    key: "local/sonnet",
                                    label: "Sonnet from Anthropic",
                                    in_use: true,
                                ),
                                device.ModelChoice(
                                    key: "local/haiku",
                                    label: "Haiku from Anthropic",
                                ),
                            ],
                            can_choose: true,
                        ),
                    ),
                    limit: .some(
                        device.Limit(
                            title: "Spend a day",
                            summary: "No limit",
                            today: "$0 today",
                            note: "What it may spend a day, across the workspace.",
                            placeholder: "Dollars",
                            set: "Set",
                            can_choose: true,
                        ),
                    ),
                    use_model: "Use",
                    in_use: "In use",
                    exceptions_title: "Always allowed",
                    stop: "Stop",
                ),
            ),
        ),
    )
}
