/// Before the first question, with the model and effort controls available.
scenario "a connected assistant" -> Assistant {
    let bot = agent("Assistant")
    stage(
        workspace.agents,
        workspace.WorkspaceAgent(
            agents: [
                workspace.Agent(
                    id: bot.agent(),
                    name: "Assistant",
                    acts_for: "ada",
                    state: .active,
                    created_at: 1,
                ),
            ],
        ),
    )
    stage(
        models.models,
        models.ModelProviders(
            providers: [
                models.ProviderView(
                    id: "work",
                    name: "Claude",
                    protocol: .anthropic,
                    endpoint: "https://api.anthropic.com",
                    configured: true,
                    enabled: true,
                    models: [
                        models.OfferedModel(
                            id: "sonnet",
                            label: "Claude Sonnet 4",
                            context_window: .some(200000),
                            vision: true,
                            tool_calling: true,
                        ),
                    ],
                    default_model: .some("sonnet"),
                    icon: .some("claude"),
                ),
            ],
        ),
    )
    chat.new_skill(chat.conversations, "Release Notes")
    root Assistant
}
