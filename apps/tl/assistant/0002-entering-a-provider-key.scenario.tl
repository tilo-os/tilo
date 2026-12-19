/// An unfinished connection, before the person has entered a credential.
scenario "entering a provider key" -> Assistant {
    stage(
        models.models,
        models.ModelProviders(
            providers: [
                models.ProviderView(
                    id: "work",
                    name: "Claude",
                    protocol: .anthropic,
                    endpoint: "https://api.anthropic.com",
                    icon: .some("claude"),
                ),
            ],
        ),
    )
    root Assistant
}
