/// The dictation card asking to listen once, for the field the person was in.
scenario "the dictation card" {
    stage(device.overlays, device.Overlays(here: "dictation"))
    stage(
        device.dictation_card,
        device.DictationCard(
            open: true,
            session: 4,
            stage: "asking",
            title: "Let Tilo listen?",
            state: .some("Waiting for your answer"),
            body: "The microphone listens once, for the field you were in. Nothing is heard before you allow it.",
            caption: .some("Tilo says the words as it hears them, then stops."),
            primary: .some(device.DictationAnswerSurface(answer: "allow", label: "Allow once")),
            secondary: .some(device.DictationAnswerSurface(answer: "deny", label: "Not now")),
            escape: "cancel",
        ),
    )
}
