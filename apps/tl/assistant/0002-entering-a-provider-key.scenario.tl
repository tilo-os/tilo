/// An unfinished connection, before the person has entered a credential.
scenario "entering a provider key" -> Assistant {
    stage(
        models.models,
        models.ModelProviders(
            providers: [
                models.ProviderView(id: "anthropic", name: "Claude", protocol: .anthropic),
            ],
        ),
    )
    root Assistant
}
