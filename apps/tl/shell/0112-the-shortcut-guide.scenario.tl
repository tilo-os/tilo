/// The shortcut guide over the desktop, as a person reading the keyboard sees it.
scenario "the shortcut guide" {
    stage(device.overlays, device.Overlays(here: "shortcut-guide"))
    stage(
        device.shortcut_guide,
        device.ShortcutGuide(
            open: true,
            modality: "keyboard",
            pairs: [
                device.GuidePair(
                    label: "Between workspaces",
                    previous: device.GuideShortcut(
                        action: "workspace-previous",
                        label: "The workspace before",
                        keys: ["Super", "PageUp"],
                    ),
                    next: device.GuideShortcut(
                        action: "workspace-next",
                        label: "The workspace after",
                        keys: ["Super", "PageDown"],
                    ),
                ),
                device.GuidePair(
                    label: "Between strips",
                    previous: device.GuideShortcut(
                        action: "strip-previous",
                        label: "The strip before",
                        keys: ["Super", "Left"],
                    ),
                    next: device.GuideShortcut(
                        action: "strip-next",
                        label: "The strip after",
                        keys: ["Super", "Right"],
                    ),
                    changed: true,
                ),
            ],
            groups: [
                device.GuideGroup(
                    title: "Windows",
                    rows: [
                        device.GuideRow(
                            label: "Close the window",
                            keys: [device.GuideKeys(keys: ["Super", "Q"])],
                        ),
                        device.GuideRow(
                            label: "Switch windows",
                            keys: [device.GuideKeys(keys: ["Alt", "Tab"])],
                        ),
                    ],
                ),
                device.GuideGroup(
                    title: "The shell",
                    rows: [
                        device.GuideRow(
                            label: "Search",
                            keys: [device.GuideKeys(keys: ["Super"])],
                        ),
                        device.GuideRow(
                            label: "Lock the screen",
                            keys: [
                                device.GuideKeys(keys: ["Super", "Escape"]),
                                device.GuideKeys(keys: ["Super", "L"], alternative: true),
                            ],
                        ),
                        device.GuideRow(label: "Take a screenshot", keys: []),
                    ],
                ),
            ],
            notes: ["Holding Super shows what the other keys reach."],
            touch: .some(
                device.GuideTouch(
                    intro: "On a touchscreen",
                    rows: [
                        device.GuideGesture(
                            label: "Back",
                            gesture: "Swipe in from the left edge",
                            fingers: 1,
                        ),
                        device.GuideGesture(
                            label: "Switch windows",
                            gesture: "Swipe up and hold",
                            fingers: 3,
                        ),
                    ],
                ),
            ),
            host: .some(
                device.GuideHost(
                    host: "the session",
                    keys: ["Super", "Q"],
                    note: "The desktop takes these keys before the app in front.",
                ),
            ),
            words: device.GuideWords(
                title: "Keyboard shortcuts",
                done: "Done",
                reopen: "Press Super and the slash key to see this again",
                cancel: "Cancel",
                navigation: "Move around",
                essentials: "Essentials",
                pointer: "Pointer",
                reset: "Reset",
                unassigned: "Not assigned",
                controller_intro: "On a controller",
            ),
        ),
    )
}
