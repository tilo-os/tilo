/// What waits for the person in the notification centre: an agent's question with choices, a
/// device's confirmation that takes away what Undo does not bring back, and a press made on
/// another computer, each under who asks and where, long names and all.
scenario "questions waiting" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/ask-1",
                "Answer",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                3,
                "Which calendar should the launch review go on?",
                .none,
                [],
                ["Team", "Launch reviews and retrospectives"],
                false,
                "",
                .none,
                .none,
                .some("studio/chat/launch"),
                invoker,
                [],
                [],
                .none,
                .none,
            ),
            waiting_record(
                "home",
                "invocations/forget-1",
                "Forget this device",
                invocations.Asker(
                    device: .some(invocations.Named(id: "phone", name: "Ada's phone")),
                ),
                2,
                "",
                .some("Ada's old ThinkPad X1 Carbon (6th generation)"),
                [],
                [],
                true,
                "",
                .none,
                .none,
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
            waiting_record(
                "studio",
                "invocations/alarm-1",
                "Set alarm",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.clocks",
                            title: "Clocks",
                            author: .some(invocations.Named(id: "mia", name: "Mia Clayton")),
                        ),
                    ),
                ),
                1,
                "",
                .some("Stand-up"),
                [invocations.Fact(label: "At", value: "09:30 every weekday")],
                [],
                false,
                "set",
                .some("alarms"),
                .some(
                    invocations.Pressed(
                        device: "desktop",
                        app: "so.tilo.clocks",
                        instance: "w9",
                        resource: "",
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
        ],
    )
}
