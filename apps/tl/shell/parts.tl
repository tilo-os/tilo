/// The keys a surface shows under it, as `ui.KeyHints`: the drawn keycaps of each chord and
/// what pressing them does, side by side, in the person's own keyboard legends. The shell never
/// writes a chord as a string, so a German keyboard's legends and a Mac's Command key read
/// right.
/// The keys of the launcher: typing searches, the arrows walk the rows, Tab and Shift+Tab walk
/// the groups, Enter opens, a modifier with it opens the row another way, Esc closes.
view key_hints_launcher() {
    ui.KeyHints {
        ui.KeyHint(["Up", "Down"], "Choose")
        ui.KeyHint(["Tab"], "Next group")
        ui.KeyHint(["Enter"], "Open")
        if shown_style() != "so.tilo.shell:web" {
            ui.KeyHint(["Shift", "Enter"], "Open as a tab")
            ui.KeyHint(["Ctrl", "Enter"], "Open beside")
            ui.KeyHint(["Alt", "Enter"], "More actions")
        }
        ui.KeyHint(["Esc"], "Close")
    }
}

/// The keys of the switcher: hold the modifier, Tab walks, letting go goes there. The walk that
/// keeps to one app is the modifier and the grave key, so that is the one named while it does.
view key_hints_switcher(this_app: Text) {
    ui.KeyHints {
        ui.KeyHint(if this_app != "" { ["Alt", "`"] } else { ["Alt", "Tab"] }, "Walk")
        ui.KeyHint(["Enter"], "Go there")
        ui.KeyHint(["Esc"], "Stay")
    }
}

/// The window's own shape, as the compositor draws it: every place that pictures a window takes
/// this aspect, so the picture fills the place and no ground shows round it. A window with no
/// window here to measure (one on another device, or a placeholder what its app left) takes the
/// shell's own shape for a window.
fn window_aspect(w: device.Window) -> Float {
    if w.width <= 0 or w.height <= 0 { 1.6 } else { w.width.to_float() / w.height.to_float() }
}

/// A window whose app stopped answering says so, with the two ways out: keep waiting for it, or
/// quit it. Wait gives the app another period to answer and takes the card away; Force quit ends
/// the app, and the window with it. Both are the window's own published actions, so a script or an
/// agent takes them the same way.
view hung_window(w: device.Window) {
    stack(gap: .tight) {
        ui.Badge("Not responding", tone: .warning)
        row(gap: .tight, align: .center, wrap: true) {
            ui.Button("Wait") {
                on press: session.wait_window(window(w))
            }
            ui.Button("Force quit", icon: .power, role: .destructive) {
                on press: session.force_quit_app(window(w))
            }
        }
    }
}

/// The same words in the window's own bar, on one line, where its tabs or its name stand. The
/// window's menu carries both answers at every width, so what the bar cannot hold is never out of
/// reach. A bar with room says the hang as the card does, its answers at the size of the bar's own
/// controls; a bar too narrow for them (`roomy` false: a phone, a tablet, a window sharing its row)
/// wears the warning mark every other surface of the shell uses, named for a reader as the badge
/// is.
view hung_bar(w: device.Window, roomy: Bool) {
    let words = std.say("Not responding")
    // The window's edge inset, as the bar's controls keep from its trailing edge.
    row(gap: .tight, align: .center, padding: .related) {
        if roomy {
            ui.Badge(words, tone: .warning)
            ui.Button(
                "Wait",
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
            ) {
                on press: session.wait_window(window(w))
            }
            ui.Button(
                "Force quit",
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
            ) {
                on press: session.force_quit_app(window(w))
            }
        } else {
            // The glyph says it on its own, so its description is the words a reader hears.
            ui.Icon(.triangle_alert, tone: .warning, description: words)
        }
    }
}

/// The card a window's own place shows while its app stopped answering: the same words as the
/// card in the overview and the switcher, standing over the window it is about so the person
/// answers it where they are working, not only where they look over their windows.
view hung_card(w: device.Window) {
    row(fill, align: .center, distribute: .center, padding: .group) {
        ui.Card {
            hung_window(w)
        }
    }
}

/// The card a window shows where its app left: what happened, why, what the app itself said of it,
/// quoted, and the two answers — ask for the app again in this same place, or dismiss what it says.
/// Everything the launch printed waits behind Details. Reopen keeps the tab, so the window that
/// comes back lands where this one stood. A window whose app is not on this device offers to get
/// it instead, and never to reopen it: the window opens into this place once the app is installed.
view crashed_card(w: device.Window) {
    if let e = w.ended {
        if e.missing {
            missing_card(w, e.what)
        } else {
            ended_card(w, e)
        }
    }
}

/// A saved window whose app this device does not have: what the tab says, the app's page in the
/// Store to get it from, and closing the window. Nothing installs until the person chooses to.
view missing_card(w: device.Window, what: Text) {
    row(fill, align: .center, distribute: .center, padding: .group) {
        ui.Card {
            stack(gap: .tight) {
                ui.Badge("Not on this device", tone: .neutral)
                ui.Text(what, role: .title)
                row(gap: .tight, align: .center, wrap: true) {
                    ui.Button("Get {w.origin_app}") {
                        // The app's page in the Store, where the person installs it.
                        on press: open_page("tilo-store:app/{w.app_key}")
                    }
                    ui.Button("Close", role: .plain) {
                        on press: session.close_tab(window(w))
                    }
                }
            }
        }
    }
}

/// The card of a window whose app ended or could not open.
view ended_card(w: device.Window, e: device.Ended) {
    // A card taller than the window at a large text scrolls rather than reaching past it: the
    // answers stay reachable at every size the person reads at.
    ui.Scroll(fill, centre: true) {
        row(align: .center, distribute: .center, padding: .group) {
            ui.Card {
                stack(gap: .tight) {
                    if e.badge != "" {
                        ui.Badge(e.badge, tone: .info)
                    } else {
                        ui.Badge("App ended", tone: .warning)
                    }
                    ui.Text(e.what, role: .title)
                    if e.why != "" {
                        ui.Text(e.why, secondary: true)
                    }
                    if e.said != "" {
                        ui.Quote(e.said)
                    }
                    if e.details != "" {
                        ui.DisclosureRow("Details") {
                            ui.Text(e.details, role: .caption, secondary: true)
                        }
                    }
                    row(gap: .tight, align: .center, wrap: true) {
                        if e.next_label != "" {
                            ui.Button(e.next_label) {
                                on press: session.open_settings(link: e.next_link)
                            }
                        } else if let label = e.retry {
                            ui.Button(label) {
                                on press: session.reopen_closed(window: w.key)
                            }
                        } else {
                            ui.Button("Reopen") {
                                on press: session.reopen_closed(window: w.key)
                            }
                        }
                        ui.Button("Dismiss", role: .plain) {
                            on press: session.close_tab(window(w))
                        }
                        if w.app_key != ""
                            and device.apps.installed.any(
                                listed -> listed.key == w.app_key and listed.removable,
                            ) {
                            ui.Button("Remove the app", role: .destructive) {
                                on press: device.uninstall(device.apps, app: w.app_key)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A remote page opens on an offer. The same well shows existing window shares
/// once the session has a picture for their tab.
/// The well belongs to this device's tab, which may differ from the tab at the source.
/// The session owns the stream and clears the frame when its viewer leaves.
view window_elsewhere(w: device.Window) {
    let title = if w.device_name != "" {
        app_line(w)
    } else {
        std.say("{w.origin_app} on another device")
    }
    if let live = watched_window(w) {
        if live.pictured and live.waiting_for == "" {
            ui.WindowWell(place: w.key, fill)
        } else {
            ui.EmptyState(
                title,
                message: if live.waiting_for != "" {
                    live.waiting_for
                } else {
                    std.say("Connecting to the live view…")
                },
                icon: .eye,
                inline: true,
            )
        }
    } else {
        let shares = device.shares
        let available = shares.available.find(
            x -> x.shown_in == w.key and x.workspace == w.workspace_key and x.as_page,
        )
        let status = shares.hosted.find(x -> x.tab == w.key and x.workspace == w.workspace_key)
        let state = status?.state ?? ""
        let reachable = state != "left" and state != "away"
        let c = device.continuity
        // A transfer asks this person's other device for the address when pressed.
        // A tab title, a grant to watch or an unrelated offer never reveals it.
        let open_here = reachable
            and c.offer != ""
            and c.tab != ""
            and c.source != ""
            and c.source == w.device.lower()
            and c.workspace == w.workspace_key
            and c.app_id == w.app_key
            and c.tab == (available?.tab ?? w.key)
        let watch = reachable and available != .none
        let message = if state == "left" {
            std.say("The other device has left the workspace.")
        } else if state == "away" {
            std.say("The other device is offline.")
        } else if open_here and watch {
            std.say(
                "Open here to browse independently. In live view, you can watch the presenter navigate and scroll.",
            )
        } else if open_here {
            std.say(
                "Open a separate page with your sign-ins on this device. The other device keeps its place.",
            )
        } else if watch {
            std.say("Follow the presenter’s navigation and scrolling. This view is read-only.")
        } else if w.as_page {
            std.say("Live sharing is off. Start sharing on the other device to watch here.")
        } else {
            std.say("This window runs on that device. Open it there to see it.")
        }
        if open_here or watch {
            row(fill, align: .center, distribute: .center, padding: .group) {
                stack(gap: .related, max: 32rem, fill: 1.0) {
                    ui.EmptyState(title, message: message, icon: .monitor, inline: true)
                    row(gap: .related, align: .center, distribute: .center, wrap: true) {
                        if open_here {
                            ui.Button("Open here", icon: .external_link, role: .primary) {
                                on press: device.take(device.continuity, offer: c.offer)
                            }
                        }
                        if watch {
                            ui.Button(
                                "Watch live",
                                icon: .eye,
                                role: if open_here { .secondary } else { .primary },
                            ) {
                                on press: device.watch(
                                    device.shares,
                                    tab: w.key,
                                    workspace: w.workspace_key,
                                )
                            }
                        }
                    }
                }
            }
        } else {
            ui.EmptyState(title, message: message, icon: .monitor, inline: true)
        }
    }
}

/// A window whose place just left the layout, drawn where the style showed it: its frame stands
/// at the last spot the layout kept for it and plays its departure, back into the control the
/// person opened it from. It takes nothing while it goes — no press, no drag, no drop — so the
/// actions of a place that has left the layout are never reachable. Every style draws a departing
/// window through this one view.
view leaving_place(s: LayoutStrip, p: LayoutPlace) {
    ui.WindowFrame(name: place_title(p), leaving: true, control: s.control, fill) {
        body: {
            // The place's own view, still, while the frame goes: the window is whole as it leaves.
            place_content(p)
        }
    }
}
