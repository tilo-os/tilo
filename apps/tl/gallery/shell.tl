/// What a pinned app is, and the picture it shows on a dock.
enum Kind {
    /// Notes
    notes (icon: .file_text)
    /// Tasks
    tasks (icon: .list_checks)
    /// Mail
    mail (icon: .mail)
}

/// One app on a dock: what it stands for and its name.
type Pinned (noun: "pinned app") {
    title: Text
    kind: Kind = .notes
}

/// The shell's page: each kind in a section of its own.
view shell_parts(g: Gallery) {
    state last: Text = ""
    state received: Text = ""
    ui.Text(
        "The parts a bar or a dock is made of: its ground, its tabs, its chips and what it drags.",
        role: .caption,
        secondary: true,
    )
    stack(max: 48rem, gap: .section) {
        part(
            "Backdrop",
            "The shell's wallpaper under everything a view draws: the person's picture covering the box, or the shell's gradient where there is none.",
        ) {
            layers(aspect: 4.0) {
                ui.Backdrop(label: "The shell's wallpaper")
            }
        }
        part(
            "Control hints",
            "The shell's hints over everything it shows: one of its controls taught beside where it is done, in the moment it is useful, and gone once the person does it.",
        ) {
            layers(aspect: 3.0) {
                // Search opens from the chord the person's shortcuts start with: Super and
                // Space until they set their own.
                ui.ControlHints(shows: true, search_keys: ["Super", "Space"]) {
                    on learn(hint: Text): note_hint(last, hint)
                    on show(hint: Text): note_hint(last, hint)
                }
            }
        }
        part("Chrome", "The ground a bar or a dock stands on, in the theme's finish.") {
            ui.Chrome(name: "A bar", shape: .square, edge: .top) {
                row(gap: .related, align: .center, padding: .related) {
                    ui.Text("A bar's body", role: .caption)
                    ui.Button("Open", icon: .folder, role: .plain) {
                        on press: set(last, "Open")
                    }
                }
            }
            ui.Chrome(name: "A dock", shape: .rounded, edge: .bottom) {
                row(gap: .related, align: .center, padding: .related) {
                    ui.Text("A dock's body, inset and rounded", role: .caption)
                }
            }
        }
        part(
            "Magnify",
            "A dock's items, the one under the pointer standing larger and its neighbours a little less.",
        ) {
            row(gap: .related, align: .end) {
                for pinned in g.chrome_apps {
                    ui.Magnify(zoom: 0.6) {
                        ui.Button(pinned.title, icon: pinned.kind.icon(), icon_only: true) {
                            on press: set(last, pinned.title)
                        }
                    }
                }
            }
        }
        part(
            "Tab strip",
            "A frame's tabs: the one in front lifted, who is at each, who opened one, and a changed one marked.",
        ) {
            ui.TabStrip(g.chrome_apps.first(), focused: true) {
                for pinned in g.chrome_apps {
                    ui.TabItem(
                        pinned,
                        title: pinned.title,
                        icon: pinned.kind.icon(),
                        modified: pinned.title == "Tasks",
                    ) {
                        presence: {
                            ui.TabFace(invoker, name: "Ada Lovelace")
                        }
                        author: {
                            if pinned.title == "Mail" {
                                ui.TabAuthor("Bo Brandt", colour: "#2f9e8f")
                            }
                        }
                    }
                }
            }
        }
        part("Bar chip", "What a bar holds: who is here, an invite, a state it stands for.") {
            row(gap: .related, align: .center, wrap: true) {
                ui.BarChip("Who is here", label: "Ada and Bo", trailing: .chevron_down) {
                    on press: set(last, "Who is here")
                }
                ui.BarChip("Invite", icon: .user_plus) {
                    on press: set(last, "Invite")
                }
                ui.BarChip("Bo is viewing", label: "Bo is viewing") {
                    on press: set(last, "Shared")
                }
            }
        }
        part(
            "Screen mirror",
            "Someone's screen under their row: their windows where they stand, and the one they work in ringed in their colour.",
        ) {
            ui.ScreenMirror(
                "Screen of Ada",
                screen_width: 1440.0,
                screen_height: 900.0,
                colour: "7c8cf8",
                height: 120.0,
            ) {
                ui.ScreenMirrorWindow(
                    "Notes",
                    app: "so.tilo.notes",
                    left: 0.05,
                    top: 0.08,
                    right: 0.55,
                    bottom: 0.9,
                    focused: true,
                )
                ui.ScreenMirrorWindow(
                    "Mail",
                    app: "so.tilo.mail",
                    left: 0.5,
                    top: 0.15,
                    right: 0.95,
                    bottom: 0.85,
                )
            }
        }
        part("Drag run", "Items a person reorders by dragging one, across or stacked.") {
            ui.DragRun(axis: .horizontal, distribute: .start, name: "Pinned") {
                on drop(moved: Pinned, at: Int): mark_moved(last, moved, at)
                for pinned in g.chrome_apps {
                    ui.DragItem(pinned, title: pinned.title) {
                        on activate: set(last, pinned.title)
                        ui.Button(pinned.title, icon: pinned.kind.icon(), icon_only: true) {
                            on press: set(last, pinned.title)
                        }
                    }
                }
            }
            ui.DragRun(axis: .vertical, align: .stretch, name: "Pinned, stacked") {
                on drop(moved: Pinned, at: Int): mark_moved(last, moved, at)
                for pinned in g.chrome_apps {
                    ui.DragItem(pinned, title: pinned.title) {
                        on activate: set(last, pinned.title)
                        ui.ListRow(pinned.title, icon: pinned.kind.icon())
                    }
                }
            }
        }
        part("Drag source and drop target", "Drag a pinned app to the card to preview the dock.") {
            for pinned in g.chrome_apps {
                ui.DragSource(
                    pinned.id(),
                    title: pinned.title,
                    preview_tiles: g.chrome_apps.map(p -> p.kind.icon() ?? "app-window"),
                ) {
                    marks: {
                        for item in g.chrome_apps {
                            ui.DragMark(
                                count: if item.kind == .mail { 3 },
                                running: item.kind == .notes,
                                selected: item.id() == pinned.id(),
                            )
                        }
                    }
                    ui.ListRow(pinned.title, icon: pinned.kind.icon())
                }
            }
            ui.DropTarget(guide_for: g.chrome_apps.map(p -> p.id()), guide_end: true) {
                on drop(target: host.Resource): dropped(received, target)
                ui.Card(title: if received == "" { "A drop target" } else { received }) {
                    ui.Text(
                        "The preview shows the selected app, running apps and unread counts.",
                        role: .caption,
                        secondary: true,
                    )
                }
            }
        }
        part("Section divider", "The line a conversation marks its first unread message with.") {
            ui.SectionDivider(tone: .accent)
        }
    }
}

/// Note the item moved, in the window's last answer.
action mark_moved(last: Text, moved: Pinned, at: Int) {
    last = "Moved {moved.title} to {at}"
}

/// Note what a drop target took, in the window's last answer.
action dropped(last: Text, target: host.Resource) {
    last = "Dropped {meta(target).noun}"
}

/// Note a hint the person learned or was shown, in the window's last answer.
action note_hint(last: Text, hint: Text) {
    last = "Hint {hint}"
}
