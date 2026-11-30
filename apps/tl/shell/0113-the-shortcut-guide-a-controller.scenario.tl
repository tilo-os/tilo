/// The shortcut guide for a controller in the person's hands.
scenario "the shortcut guide, a controller" {
    stage(device.overlays, device.Overlays(here: "shortcut-guide"))
    stage(
        device.shortcut_guide,
        device.ShortcutGuide(
            open: true,
            modality: "controller",
            buttons: [
                device.GuideButtons(
                    label: "Switch windows",
                    first: ["Bumper left"],
                    second: .some(["Bumper right"]),
                ),
                device.GuideButtons(label: "Quick settings", first: ["Guide"]),
                device.GuideButtons(
                    label: "Close the window",
                    first: ["B"],
                    second: .some(["X"]),
                ),
            ],
            words: device.GuideWords(
                title: "Controller",
                done: "Done",
                reopen: "Hold the guide button to see this again",
                cancel: "Cancel",
                navigation: "Move around",
                essentials: "Essentials",
                pointer: "Pointer",
                reset: "Reset",
                unassigned: "Not assigned",
                controller_intro: "What the buttons in your hands do",
            ),
        ),
    )
}
