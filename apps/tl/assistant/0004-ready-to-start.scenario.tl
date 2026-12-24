/// A model is available before the first chat has been started.
scenario "ready to start" -> Assistant {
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
    root Assistant
}
