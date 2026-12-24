app so.tilo.shell "Shell" (
    icon: .panel_top,
    category: .system,
    window: shell_settings for Shell,
    resources: .own,
)

use so.tilo.session as session
use desktop as desktop
use so.tilo.settings.sections as prefs
use tilo.styles as styles

root layout: Layout

default view shell_view for layout

default view shell_settings for Shell

/// The person's layout as a window or a display shows it: the style the person picked
/// (`Viewing.style`), drawing the layout.
///
/// This is the layout's default view, so it is the one view a style is drawn *through* and
/// never one of the styles: a style is a view of the layout any installed package
/// declares (`shell.md` §6), found by the type its one parameter takes, never a keyword and never
/// this view's name. `show` draws the style `Viewing.style` names, in the package it names.
///
/// The traditional desktop is the one style that is the chrome's too: picking its layout
/// (`apply` of `windows_desktop`) lays the shell out that way, as picking it in the switch does.
///
/// A style that does not load — its package did not compile against the shell and the session,
/// or its view failed — draws the built-in strips instead, and the person's choice stays as it
/// was: the session marks the style `loads: false` with why, and raises a notice naming it
/// (`shell.md` §6, "Nothing can lock a person out"). Fixing the package flips it back, and the
/// shell shows the chosen style again without a restart.
///
/// The style is read from the session's reading of the person's choice, never from the record
/// here: a record this device cannot read must not take the shell's own screen with it. The parts
/// that do read it — the style menu, the person's menu — say why where they stand, and the bar
/// and the dock, which are the person's way out, keep drawing.
view shell_view(a: Layout) screen "Desktop shell" {
    // Only this display needs a way back from a live preview.
    state previewing: Text = ""
    let chosen = shown_style()
    layers {
        // A secondary press on the shell, where nothing of it took the press, is the workspaces'
        // own menu at the pointer: the same rows the bar's workspace button opens, so a person
        // reaches their workspaces anywhere on the shell.
        ui.ContextMenu {
            for w in layout.workspaces {
                if w.current {
                    // The workspace in front is marked, not offered: the person is already here,
                    // so there is nowhere for a press to take them.
                    ui.MenuItem(w.name, checked: true)
                } else {
                    ui.MenuItem(w.name, checked: false) {
                        on choose: session.switch_workspace(workspace: w.key)
                    }
                }
            }
            ui.MenuItem("New workspace", icon: .plus) {
                on choose: session.new_workspace()
            }
            ui.MenuItem("Join a workspace", icon: .users) {
                on choose: session.join_workspace()
            }
            if device.people.may_invite {
                ui.MenuItem("Invite someone", icon: .user_plus) {
                    on choose: device.show_invite(device.invite)
                }
            }
            ui.MenuItem("Workspace settings", icon: .settings) {
                on choose: session.workspace_settings()
            }
            ui.MenuItem("Overview", icon: .layout_grid) {
                on choose: session.overview()
            }
            ui.MenuItem("Edit desktop", icon: .settings) {
                on choose: edit_desktop(shell, "dock")
            }
            ui.MenuItem("Style settings", icon: .settings) {
                on choose: open_style_settings(shell)
            }
        }
        // The chosen style's own settings, over whatever the style drew: the system's one
        // settings place for a style, opened from the bar's style menu (`style_menu`,
        // `strips.tl`) and drawn here rather than by each style, so every style — the shipped
        // four and any a person or agent wrote — gets settings at the same place and by the
        // same actions (`shell.md` §6). A style that draws no bar
        // is reached by Settings, which shows the same panel. A phone's shell is narrower than
        // the settings are wide, so there they take the screen rather than a panel over it.
        if shell.editing != "" {
            // Keep the drop lanes behind every control. Only their animated
            // guides belong above the dock, windows and inspector.
            // The guides share each corner along its diagonal.
            let across = space.width * space.rem
            let along = space.height * space.rem
            stack(at: .top) {
                edge_target(shell, .top, across)
            }
            stack(at: .bottom) {
                edge_target(shell, .bottom, across)
            }
            stack(at: .leading) {
                edge_target(shell, .left, along)
            }
            stack(at: .trailing) {
                edge_target(shell, .right, along)
            }
            // Preview the real places, without the desktop's resize or drop handlers.
            // Only the editor's handles and edge targets may rearrange the chrome.
            shell_around(a, shown_style() == "so.tilo.shell:desktop", .none, false) {
                if not space.compact and shown_style() == "so.tilo.shell:desktop" {
                    editor_windows(a, fill)
                } else {
                    stack(fill) {
                    }
                }
            }
        } else if shell.settings_open and space.compact {
            style_sheet()
        } else {
            if loads_style(chosen) {
                show(a, view: chosen, fill)
            } else {
                show(a, view: "so.tilo.shell:strips", fill)
            }
            if shell.settings_open {
                style_panel()
            }
        }
        // What the person keeps on the shell sits over the style and under every surface, its
        // own cards below a settings panel or a sheet: a display too narrow for a strip and a
        // panel side by side has room for neither widget.
        if not space.compact and shell.editing == "" {
            widget_layer(space.width * space.rem, space.height * space.rem)
        }
        // The control hints stand over all of it: a hint teaches a control beside where it is,
        // whatever the style drew there.
        if shell.editing != "" or previewing != "" and not shell.settings_open {
            desktop_editor(
                shell,
                space.compact,
                space.width * space.rem,
                space.height * space.rem,
                previewing,
            )
        } else {
            control_hints()
        }
    }
}

/// Whether the style `chosen` loads, as the device lists it and this session marks it
/// (`Style.loads`): a style not listed yet is one nothing has said anything against, so it is
/// drawn and, if it cannot be, the failed state the runtime draws stands in for it.
fn loads_style(chosen: Text) -> Bool {
    if let found = styles.installed.offered.find(s -> s.style == chosen) {
        return found.loads
    }
    true
}

/// The style the person shows, as the session publishes the choice it read from their record
/// (`styles.installed.current`, a package and a view): the strips when it names none, and while
/// the record cannot be read here — a preference never takes the bar and the dock away.
fn shown_style() -> Text {
    let chosen = styles.installed.current
    if chosen != "" { chosen } else { "so.tilo.shell:strips" }
}

/// The time, to the minute. What runs now — a call, a timer — is a live activity, which the
/// shell's live pill shows with what it reads now. Its room is the widest minute in the person's
/// style and language, so the bar beside it never moves as the clock ticks.
view clock(compact: Bool) {
    // Until the first minute arrives there is no label to measure or paint.
    if device.time.clock != "" {
        ui.Text(
            device.time.clock,
            role: if compact { .label } else { .subheading },
            numeric: true,
            lines: 1,
            reserve: device.time.clock_widest,
        )
    }
}

/// The top bar: the parts the person put on it, in their order, each a view of its own, so a change
/// runs only the part that reads it. The bar is a run the person reorders by dragging a part, and a
/// part dragged onto it from the settings lands where it is dropped; letting go runs one action,
/// `place_part`. A part is a cluster of its own, so on a bar with room the parts stand a section
/// apart and no part's press target reaches the next; a compact bar packs them a sibling gap apart
/// so they stay on it. A compact bar keeps the clock, the workspace, the connection, the charge,
/// the notifications and the person's own face; who is here and the sound give way there, and a
/// question put to the person always keeps its place.
///
/// On the canvas the canvas is the whole screen (`canvas.md` §7): the bar keeps only what a
/// person needs on any screen — the time, the notices and the person — and a question put to
/// the person. The style and the workspaces are in the person's own menu and in Settings,
/// not in a control that is always there (`canvas_keeps`).
view bar(shared: Option<LayoutStrip>) {
    let s = shell
    let roomy = space.width_class == .expanded or space.width_class == .wide
    // What the bar's room allows each part: a part is drawn in a box of its own size, so it is
    // told the bar's width rather than reading its own.
    let compact = space.compact
    let wide = space.width_class == .wide
    // The display in use carries the whole bar; each other display carries the compact one, as
    // the desktop's own bars do: what a person reaches for where their work is (the sounds, the
    // connection, the charge, the notices, the people) stays where they work.
    let elsewhere = not on_primary()
    // Keep Stop in reach after switching windows, even where the roster normally
    // gives way. On a phone it fits beside the clock. With very large text, the
    // share takes that spot as the other live notices do.
    let sharing = not device.shares.sharing.is_empty() or not device.shares.starting.is_empty()
    let beside_clock = sharing
        and compact
        and not elsewhere
        and s.bar_parts.any(part -> part.kind == .people and part.shown)
    let clock_yields = beside_clock and space.width < 20.0
    let narrow = bar_is_narrow(space.width) or beside_clock
    let nobody = device.overlays.ask == "" and (compact or frames_style()) and not sharing
    if compact and not sharing and device.overlays.ask == "" {
        // A touch target stays a full target. The person's menu also holds
        // the workspace and style choices, so they need no second button.
        row(gap: .tight, align: .center, fill) {
            if not frames_style() {
                ui.Button("Overview", icon: .tilo, icon_only: true, role: .bar) {
                    on press: session.overview()
                }
            }
            clock_or_news(true, true, false, false)
            spacer
            if not frames_style() {
                network_status()
                battery_status(true)
            }
            bell(false, "")
            person_menu(false)
        }
    } else {
        ui.DragRun(
            axis: .horizontal,
            name: bar_name(s.bar_edge),
            gap: if beside_clock {
                .tight
            } else if compact or not wide { .sibling } else { .section },
        ) {
            on drop(moved: BarPart, at: Int): place_part(s, moved, at)
            for part in s.bar_parts {
                if part.shown
                    and (wide or not part_gives_way(part, roomy))
                    and (not elsewhere or part_keeps_compact(part.kind))
                    and not (part.kind == .people and nobody)
                    and not (part.kind == .clock and clock_yields)
                    and (not frames_style() or canvas_keeps(part) or s.tuned) {
                    ui.DragItem(
                        part,
                        title: part_name(part.kind),
                        group: if part.kind == .clock or part.kind == .people and beside_clock {
                            .center
                        } else if part.kind == .people or part.kind == .status {
                            .trailing
                        } else if part.kind == .spacer { .space } else { .leading },
                    ) {
                        if part.kind == .spacer {
                            bar_part(part, narrow, compact, wide, sharing)
                        } else {
                            layers {
                                ui.ContextMenu {
                                    ui.MenuItem("Hide {part_name(part.kind)}", icon: .eye_off) {
                                        on choose: show_part(s, part, on: false)
                                    }
                                    ui.MenuItem("Style settings", icon: .settings) {
                                        on choose: open_style_settings(s)
                                    }
                                }
                                if part.kind == .strip and shared != .none {
                                    row(gap: .related, align: .center) {
                                        strip_part(wide)
                                        if let s = shared, p = strip_place(layout, s) {
                                            ui.Swapped(shown: p.key, motion: .brisk) {
                                                ui.Text(
                                                    place_own_title(p),
                                                    role: .label,
                                                    lines: 1,
                                                    truncate,
                                                    max: 11rem,
                                                )
                                            }
                                        }
                                    }
                                } else {
                                    bar_part(part, narrow, compact, wide, sharing)
                                }
                            }
                        }
                    }
                }
            }
            trailing: {
                if let focused = shared {
                    window_controls(
                        focused,
                        strip_place(layout, focused),
                        shell_lists(false, true),
                        false,
                    )
                }
            }
        }
    }
}

/// Another of the person's devices has an app in front: the app and that device, and a press
/// continues it here, at the resource it shows there and through the same view. Putting it away
/// hides it here until that device's front window moves again, so a person who said no is not
/// asked twice; the offer and the two answers are the resource's own (`device.continuity`).
view continuity_offer(wide: Bool, sharing: Bool) {
    let c = device.continuity
    let running = c.app
    let elsewhere = c.device
    let take = std.say("Continue {running} from {elsewhere}")
    let dismiss = std.say("Dismiss {running} from {elsewhere}")
    // Keep a single menu on a narrow bar or while sharing. The way to stop
    // sharing stays in the same place when a handoff arrives or goes away.
    if not wide or sharing {
        sharing_indicator(wide, take, dismiss)
    } else if c.offer != "" {
        // Keep both controls directly in the bar's row. A nested row splits the
        // space evenly with the people beside it, clipping the longer handoff.
        // Hover and speech keep the full device name.
        ui.BarChip(
            take,
            label: std.say("Continue {running}"),
            icon: .monitor_smartphone,
            label_width: 120.0,
        ) {
            on press: device.take(device.continuity, offer: c.offer)
        }
        ui.Button(
            dismiss,
            icon: .x,
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            on press: device.dismiss(device.continuity, offer: c.offer)
        }
    }
}

/// Whether the part draws the display in use: the one the person made primary. A view drawn
/// with no display reading (a shot, a test) is the display in use, so a shell that is not told
/// which display it stands on draws the whole bar rather than a compact one.
fn on_primary() -> Bool {
    return device.screen.connector == "" or device.screen.primary
}

/// Whether a part stays on a display that is not the one in use: a compact bar keeps what a
/// glance needs anywhere (the system's menu, the workspace, the strip, the time and the gap
/// that spreads them), and gives up what serves the person where they work (the window's menus,
/// the sounds, the connection, the charge, the notices, the people and the running work).
fn part_keeps_compact(kind: BarPartKind) -> Bool {
    return kind == .menu
        or kind == .workspace
        or kind == .strip
        or kind == .clock
        or kind == .spacer
}

/// Whether the canvas's bar keeps a part (`canvas.md` §7, "The canvas is the whole screen"): the
/// time, the status cluster (which on the canvas is the notices and the person, `bar_part`), a
/// question put to the person, and the spacer that spreads them.
fn canvas_keeps(part: BarPart) -> Bool {
    part.kind == .clock or part.kind == .status or part.kind == .people or part.kind == .spacer
}

/// Whether a part of the bar gives way on a bar narrower than a wide one: the strip and the
/// focused window's menu below an expanded bar (a phone, a tablet, or large text), and the
/// tasks and the agents, which run longest, below a wide one. The menu, the workspace, the clock,
/// the status and a question put to the person always keep their room — the menu alone on a bar
/// narrower than a compact one, where its preset switch gives way (`bar_part`). The bar decides
/// by its width, so a part that gives way leaves no room behind; the bar's parts must never press
/// into each other (the overview shows what gave way).
fn part_gives_way(part: BarPart, roomy: Bool) -> Bool {
    if part.kind == .tasks or part.kind == .agent {
        return true
    }
    return not roomy and (part.kind == .strip or part.kind == .app_menu)
}

/// Whether the bar is too narrow to hold its parts at their roomiest: a phone, or a short window
/// with large text. Room enough for the menu, the workspace's name, the clock and the status
/// beside each other starts at about this width; below it the parts pack a tighter gap apart, the
/// workspace keeps only its icon and the preset switch gives way, so the person's own face at the
/// end never goes off the bar.
fn bar_is_narrow(width: Float) -> Bool {
    return width < 26.0
}

/// One part of the bar, drawn from what it is. Who is here is its faces alone, one button that
/// opens the roster of everyone here and names them to assistive technology (`people_button`);
/// a question put to the person stands beside them, their answer or their putting it off, never
/// a banner over their windows. The status part leads with the running applications' tray
/// items, each under the app's own words for it, then the device's own status, the notifications,
/// and the person's own face at the far end. On a compact bar the tray items and the sound give
/// way: what a glance needs — the clock, the workspace, the connection, the charge, the
/// notifications and the person's own face — keeps its room. `narrow`, `compact` and `wide` are
/// the bar's own room (`bar`), never the part's: a part stands in a box its own size.
view bar_part(part: BarPart, narrow: Bool, compact: Bool, wide: Bool, sharing: Bool) {
    if part.kind == .spacer {
        spacer
    } else if part.kind == .clock {
        clock_or_news(compact, narrow, false, false)
    } else if part.kind == .menu {
        row(gap: if wide { .related } else { .tight }, align: .center) {
            ui.MenuButton(
                "Tilo",
                icon: .tilo,
                icon_only: true,
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
            ) {
                ui.MenuItem("Overview", icon: .layout_grid) {
                    on choose: session.overview()
                }
                layout_edits()
                ui.MenuItem("Settings", icon: .settings) {
                    on choose: session.open_settings(link: "settings://system")
                }
                ui.MenuItem("About this computer", icon: .info) {
                    on choose: session.about(open: true)
                }
            }
            // The switch between the styles, in the bar itself rather than in a row of
            // its own, so nothing stands between a window and the bar. A bar too narrow for it
            // beside the clock and the status gives it up, as it gives up the strip and the
            // focused window's menu; the same switch is a page of Settings, so the style a
            // person picked is never out of reach, and no control is pressed into its neighbour
            // to keep it here.
            if not narrow {
                style_menu(shell.editing == "" or compact or not wide)
            }
        }
    } else if part.kind == .workspace {
        workspace_menu(narrow, compact, wide)
    } else if part.kind == .app_menu {
        action_bar(layout)
    } else if part.kind == .strip {
        strip_part(wide)
    } else if part.kind == .people {
        row(gap: .related, align: .center) {
            if not compact and not frames_style() {
                // Keep the roster as one counted button where a second control
                // has to fit beside it on a tablet.
                people_button(hide_faces: not wide and (sharing or device.continuity.offer != ""))
                // Someone new is one press from the faces, as the Rust bar's invite was: the
                // launchpad's invite card, which the session's own action opens.
                // Where the workspace lets this person invite: the same reading the roster
                // offers its invite from, so the bar never offers a press the sheet can only
                // refuse.
                if wide and device.people.may_invite {
                    ui.Button(
                        "Invite someone",
                        icon: .user_plus,
                        icon_only: true,
                        role: .bar,
                        size: if shell.bar_size == .small {
                            .small
                        } else if shell.bar_size == .large { .large } else { .regular },
                    ) {
                        on press: session.launchpad(card: "invite")
                    }
                }
            }
            continuity_offer(wide, sharing)
        }
    } else if part.kind == .agent {
        for a in device.agents.sessions {
            agent_chip(a)
        }
    } else if part.kind == .tasks {
        // What works for the person now: each agent session here, as its own chip.
        row(gap: .related, align: .center) {
            for a in device.agents.sessions {
                agent_chip(a)
            }
        }
    } else if part.kind == .status and frames_style() {
        // The canvas's bar: the notices and the person, whose menu holds the style and the
        // workspaces the canvas does not keep on its bar.
        row(gap: .related, align: .center) {
            bell(false, "")
            person_menu(false)
        }
    } else if part.kind == .status {
        // Sharing adds a way to stop beside the clock. Keep the compact bar's
        // usual spacing here too so both the bell and the person's full touch
        // target fit at the edge. Wider bars leave the cluster more room.
        let recording = not device.sound.uses.is_empty()
        let crowded = compact and sharing or not wide and recording
        row(gap: if crowded { .tight } else { .related }, align: .center) {
            // What is live now — a video playing, a timer running — by its own view, on every
            // bar, compact or not: it is what a glance at the bar is for while it lasts.
            live_pill(compact: compact, wide: wide)
            if not compact and not device.tray.items.is_empty() {
                row(gap: .related, align: .center) {
                    for item in device.tray.items {
                        // A press opens the item's window, or its menu when it is one: the app's
                        // own, placed by the app. Right-clicking opens its dbusmenu entries (or
                        // asks the app for its context menu). The app's unread count rides the
                        // control, and a pulsing mark says it wants the person.
                        layers {
                            ui.ContextMenu {
                                if item.menu_entries.is_empty() {
                                    ui.MenuItem("Open", icon: .external_link) {
                                        on choose: device.open_tray_item(device.tray, key: item.key)
                                    }
                                    ui.MenuItem("Show menu", icon: .menu) {
                                        on choose: device.context_menu_tray_item(
                                            device.tray,
                                            key: item.key,
                                        )
                                    }
                                } else {
                                    for entry in item.menu_entries {
                                        ui.MenuItem(
                                            entry.label,
                                            disabled: not entry.enabled,
                                            checked: entry.toggled == .some(true),
                                        ) {
                                            on choose: device.choose_tray_menu(
                                                device.tray,
                                                key: item.key,
                                                entry_id: entry.entry_id,
                                            )
                                        }
                                    }
                                }
                            }
                            ui.Button(
                                item.title,
                                icon: if item.menu { .menu } else { .app_window },
                                role: .bar,
                                size: if shell.bar_size == .small {
                                    .small
                                } else if shell.bar_size == .large { .large } else { .regular },
                                count: item.badge,
                                alert: item.attention,
                            ) {
                                on press: device.open_tray_item(device.tray, key: item.key)
                            }
                        }
                    }
                }
            }
            // What is using the camera or the microphone now: a glyph each, naming the first app
            // in reach and how many more, and a press that opens the quick settings where sound
            // and capture are changed.
            // The name stays available to assistive technology. On a tablet
            // the icon leaves the roster its full touch target beside the clock.
            capture_status(not wide)
            // The device's own status: the sound's level, the connection the machine's traffic
            // leaves on, and the pack's charge. Each reads the resource the session publishes —
            // the sound, the network and the battery `quick.tl` reads and changes too, so the bar
            // and the panel show one fact, never a copy — and each press opens the quick settings,
            // the one place a person changes them.
            // Below a wide bar, what is live takes the sound's place: the sound is in quick
            // settings, a press away, as on a compact bar.
            if not compact and not (live_on_bar() and not wide) {
                volume_status()
            }
            if not compact or folders_need_person(device.folders.folders) {
                sync_status()
            }
            network_status()
            battery_status(compact or crowded)
            bell(false, "")
            // The person's own face opens their own card: their name, status and colour, their
            // devices, pairing a new one and Settings. A question put to them shows as its dot
            // here, and their card is where it is asked properly; a person the session has not
            // named yet still has a face, since that is where the name is set.
            // The name the workspace calls whoever holds the face, as the session publishes it to
            // this window's reading, or none while nobody has named them: the card is where that
            // name is set, so it says "You" meanwhile.
            let person = invoker.name() ?? ""
            ui.Button(
                if device.overlays.ask != "" {
                    std.say("{device.overlays.ask}: open your card")
                } else if person != "" {
                    std.say("{person}: open your card")
                } else { std.say("You: open your card") },
                faces: [invoker],
                dot: device.overlays.ask != "",
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
            ) {
                on press: device.show_person(device.people, person: "self")
            }
        }
    }
}

/// The workspace in front, opening the workspaces to switch between and the actions on this
/// device's workspaces. On a compact bar, where the clock and the status leave no room for the
/// name, it is the workspaces' icon, named for the workspace; a shell whose workspace the session
/// has not published a name for still opens by the workspaces' name. `narrow`, `compact` and
/// `wide` are the bar's room (`bar`).
view workspace_menu(narrow: Bool, compact: Bool, wide: Bool) {
    state renaming: Text = ""
    state renamed: Text = ""
    let name = if front_workspace_name() != "" { front_workspace_name() } else { "Workspaces" }
    let current = layout.workspaces.find(w -> w.current)
    if layout.waiting {
        // Which workspace is the person's is still the daemon's to say: no name stands here
        // that may not be theirs.
        ui.Skeleton(.chip)
    } else if renaming != "" {
        ui.TextInput(
            bind: renamed,
            placeholder: layout.workspaces.find(w -> w.key == renaming)?.name ?? "Workspace name",
            autofocus: true,
        ) {
            on submit: rename_workspace(renaming, renamed).then(set(renaming, ""))
            on cancel: set(renaming, "")
        }
    } else {
        // A compact bar has the clock and the status beside the menu already, so the workspace
        // keeps its icon there; its name stands where there is room for it, and gives way too
        // where a folder or something live needs the room below a wide bar.
        // The monitor marks a hosted session. Its full name belongs
        // with the workspace choices, where it can be read even on a tablet.
        let hosted_at = layout.hosted_at
        let icon_only = compact or narrow or live_on_bar() and not wide
        ui.MenuButton(
            name,
            icon: if hosted_at != "" { .monitor } else if icon_only { .layers },
            icon_only: icon_only,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            if hosted_at != "" {
                ui.MenuItem(std.say("Hosted at {hosted_at}"), icon: .monitor, disabled: true)
                ui.MenuSeparator()
            }
            for w in layout.workspaces {
                if w.home != "" {
                    // Where the shell is a page, each workspace is a page of its own: the menu
                    // leads to it as the workspaces' own cards do (`workspaces.tl`).
                    ui.MenuItem(w.name, checked: w.current, link: w.home)
                } else if w.current {
                    // The workspace in front is marked, not offered: the person is already here,
                    // so there is nowhere for a press to take them.
                    ui.MenuItem(w.name, checked: true)
                } else {
                    ui.MenuItem(w.name, checked: false) {
                        on choose: session.switch_workspace(workspace: w.key)
                    }
                }
            }
            ui.MenuItem("New workspace", icon: .plus) {
                on choose: session.new_workspace()
            }
            ui.MenuItem("Join a workspace", icon: .users) {
                on choose: session.join_workspace()
            }
            if device.people.may_invite {
                ui.MenuItem("Invite someone", icon: .user_plus) {
                    on choose: device.show_invite(device.invite)
                }
            }
            if let cur = current {
                ui.MenuItem("Rename {cur.name}", icon: .pencil) {
                    on choose: set(renaming, cur.key).then(set(renamed, ""))
                }
                ui.MenuItem("Delete {cur.name}", icon: .trash, destructive: true) {
                    on choose: session.delete_workspace(workspace: cur.key)
                }
            }
            ui.MenuItem("Workspace settings", icon: .settings) {
                on choose: session.workspace_settings()
            }
            ui.MenuItem("Overview", icon: .layout_grid) {
                on choose: session.overview()
            }
            // The workspace's history is the system's, drawn by the Activity app: the menu opens that
            // window on this workspace, so what happened, who did it and what can be taken back stand
            // where the person expects the system's own views.
            ui.MenuItem("History", icon: .history) {
                on choose: session.activity(workspace: front_workspace(), view: "explore")
            }
        }
    }
}

/// Name the workspace `key` what the person typed: the workspace's own published `rename`, so the
/// name reaches every device and every list of it. A blank name is nothing to do.
action rename_workspace(key: Text, name: Text) {
    if name.trim() != "" {
        session.rename(workspace: key, name: name.trim())
    }
}

/// The strip shown, at the bar's left end, as a menu of the workspace's strips under it: the one
/// press that switches strip, a new one, and — for the strip in front — renaming it, removing it
/// when it is empty, and moving it along the workspace. Every change is one of the session's
/// arranging actions (`shell:layout`), so a press, a script and an agent make the same change.
///
/// Renaming types over the button where it stands, rather than in a sheet: the strip's name is
/// what the person is looking at, and Enter keeps it.
view strip_part(wide: Bool) {
    state renaming: Text = ""
    state renamed: Text = ""
    let workspace = shown_workspace(layout)?.key ?? ""
    let strips = rows_of(layout, workspace)
    // The strip this display shows: displays worked on apart each name their own.
    let current = row_in_front_here(layout, strips) ?? strips.first()
    if renaming != "" {
        ui.TextInput(
            bind: renamed,
            name: "Strip name",
            placeholder: strips.find(r -> r.key == renaming)?.name ?? "Strip name",
            autofocus: true,
        ) {
            on submit: rename_strip(renaming, renamed).then(set(renaming, ""))
            on cancel: set(renaming, "")
        }
    } else if let shown = current {
        // Workspace and first strip often share a name. Keep separate
        // controls with distinct accessible names and only print it once.
        let repeats = shown.name == front_workspace_name()
            and shell.bar_parts.any(part -> part.kind == .workspace and part.shown)
        row(gap: .tight, align: .center) {
            if strips.len() > 1 and strip_steps_in_bar(shell, wide) {
                strip_steps(strips, shown, workspace, named: false)
            }
            ui.MenuButton(
                if repeats { "Strip {shown.name}" } else { shown.name },
                icon: .columns_2,
                icon_only: repeats,
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
            ) {
                let windows = strips_of(layout, shown.key).filter(x -> not x.leaving)
                if windows.len() > 1 {
                    for each in windows {
                        if let p = strip_place(layout, each) {
                            ui.MenuItem(
                                place_title(p),
                                checked: each.key == strip_in_front(layout),
                                icon: .app_window,
                            ) {
                                on choose: show_place(the_place(p.key))
                            }
                        }
                    }
                    ui.MenuSeparator()
                }
                for r in strips {
                    ui.MenuItem(r.name, checked: r.key == shown.key, icon: .columns_2) {
                        on choose: session.show_strip(workspace: workspace, strip: r.key)
                    }
                }
                ui.MenuSeparator()
                ui.MenuItem("New strip", icon: .plus) {
                    on choose: session.new_strip()
                }
                if let cur = current {
                    ui.MenuItem("Rename {cur.name}", icon: .pencil) {
                        on choose: set(renaming, cur.key).then(set(renamed, ""))
                    }
                    if let before = strips.previous(cur) {
                        ui.MenuItem("Move {cur.name} left", icon: .arrow_left) {
                            on choose: session.move_strip(strip: cur.key, before: before.key)
                        }
                    }
                    if let at = strips.index_of(cur) {
                        if at + 1 < strips.len() {
                            ui.MenuItem("Move {cur.name} right", icon: .arrow_right) {
                                on choose: if let after = strips.at(at + 2) {
                                    session.move_strip(strip: cur.key, before: after.key)
                                } else { session.move_strip(strip: cur.key) }
                            }
                        }
                    }
                    if strips.len() > 1 {
                        ui.MenuSeparator()
                        // Its windows are carried into the strip after it, so deleting it takes
                        // nothing from the person.
                        ui.MenuItem("Delete {cur.name}", icon: .trash, destructive: true) {
                            on choose: session.delete_strip(strip: cur.key)
                        }
                    }
                }
            }
        }
    }
}

/// The strips list: every strip of the workspace in front, to switch to, and a new one. It stands
/// at the shell's leading edge while `show-strips` asks for it, as the strip switcher does, and
/// choosing a strip closes it; Done puts it away without switching.
view strips_list() {
    let workspace = front_workspace()
    ui.Card(title: "Strips") {
        stack(gap: .tight) {
            for r in layout.rows.filter(r -> r.workspace == workspace) {
                ui.ListRow(r.name, icon: .columns_2, selected: r.current) {
                    on activate: session.show_strip(workspace: workspace, strip: r.key)
                }
            }
            ui.Button("New strip", icon: .plus) {
                on press: session.new_strip()
            }
            ui.Button("Done", role: .plain) {
                on press: session.show_strip(workspace: workspace, strip: front_row_key())
            }
        }
        // The workspace's history is the system's, drawn by the Activity app: the row opens that
        // window on this workspace, so what happened, who did it and what can be taken back stand
        // where the person expects the system's own views.
        ui.Button("History", icon: .history, role: .plain) {
            on press: session.activity(workspace: front_workspace(), view: "explore")
        }
    }
}

/// The key of the row in front of the workspace in front: what showing it again answers, and how
/// the strips list puts itself away without switching away.
fn front_row_key() -> Text {
    let w = front_workspace()
    return layout.rows.find(r -> r.workspace == w and r.current)?.key ?? ""
}

/// Whether the strip `row` holds no window: removing it takes nothing from the person, and the
/// session refuses a strip that still does.
fn strip_is_empty(row: Text) -> Bool {
    return layout.strips
        .filter(s -> s.row == row)
        .all(s -> layout.places.filter(p -> p.strip == s.key).is_empty())
}

/// Name the strip `key` what the person typed: one arranging action of the session's, so a
/// script and an agent rename as a press does. A blank name is nothing to do.
action rename_strip(key: Text, name: Text) {
    if name.trim() != "" {
        session.rename(strip: key, name: name.trim())
    }
}

/// The person's own menu, as their face on the bar: the styles to show the shell as, the
/// chosen style's settings, and the workspaces to switch between, folded under one row. Where
/// the bar keeps no style switch and no workspace menu of its own (the canvas), this is where a
/// person finds them; Settings has the same.
view person_menu(tray: Bool) {
    let me = invoker.name() ?? "You"
    let face = invoker
    ui.MenuButton(
        if tray { device.time.clock } else { "{me}: style and workspaces" },
        faces: if not tray { [face] } else { [] },
        role: if tray { .plain } else { .bar },
        size: if tray or shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
    ) {
        if tray {
            ui.MenuItem("Notifications", icon: .bell) {
                on choose: device.show_surface(device.overlays, surface: "centre")
            }
        }
        if taskbar_status_available(shell) {
            ui.MenuItem("Quick settings", icon: .sliders_horizontal) {
                on choose: device.show_surface(device.overlays, surface: "quick-settings")
            }
            if space.compact or shell.preset == .windows {
                ui.MenuItem("Edit desktop", icon: .pencil) {
                    on choose: edit_desktop(shell, "dock")
                }
            }
        }
        workspace_view_menu()
        ui.MenuItem("Settings for {style_title()}", icon: .settings) {
            on choose: open_style_settings(shell)
        }
        for w in layout.workspaces {
            if w.current {
                // The workspace in front is marked, not offered: the person is already here.
                ui.MenuItem(w.name, checked: true, group: "Workspaces")
            } else {
                ui.MenuItem(w.name, checked: false, group: "Workspaces") {
                    on choose: session.switch_workspace(workspace: w.key)
                }
            }
        }
        ui.MenuItem("New workspace", icon: .plus, group: "Workspaces") {
            on choose: session.new_workspace()
        }
        ui.MenuItem("Join a workspace", icon: .users, group: "Workspaces") {
            on choose: session.join_workspace()
        }
        ui.MenuItem("Workspace settings", icon: .settings, group: "Workspaces") {
            on choose: session.workspace_settings()
        }
        ui.MenuItem("Overview", icon: .layout_grid, group: "Workspaces") {
            on choose: session.overview()
        }
        ui.MenuItem("History", icon: .history, group: "Workspaces") {
            on choose: session.activity(workspace: front_workspace(), view: "explore")
        }
        ui.MenuItem("About Tilo", icon: .info, group: "Tilo") {
            on choose: session.about()
        }
        ui.MenuItem("Who is here", icon: .users, group: "People") {
            on choose: device.show(device.people)
        }
        ui.MenuItem("Your card", icon: .user, group: "People") {
            on choose: device.show_person(device.people, person: "self")
        }
    }
}

/// What is using the camera or the microphone right now, as the bar's capture indicator: the
/// glyph of what is watched and of what is heard, naming the first app in reach and how many more,
/// and a press that opens the quick settings, where the sound and the capture are changed. Nothing
/// while nothing takes either.
view capture_status(compact: Bool) {
    let uses = device.sound.uses
    if not uses.is_empty() {
        let listening = uses.any(u -> u.kind == .microphone)
        let watching = uses.any(u -> u.kind == .camera)
        let label = if watching and listening {
            "Camera and microphone in use"
        } else if let taking = uses.first() {
            let more = uses.len() - 1
            if watching {
                if more == 0 {
                    "{taking.label} is using the camera"
                } else {
                    "{taking.label} and {more} more are using the camera"
                }
            } else if more == 0 {
                "{taking.label} is using the microphone"
            } else {
                "{taking.label} and {more} more are using the microphone"
            }
        } else { "Capture in progress" }
        ui.Button(
            label,
            icon: if watching { .camera } else { .mic },
            icon_only: compact,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
            alert: listening,
        ) {
            on press: device.show_surface(device.overlays, surface: "quick-settings")
        }
    }
}

/// The same readings stand alone in the bar and open together in the taskbar.
enum StatusGlyph {
    settings (icon: .sliders_horizontal)
    sound (icon: .volume_2)
    muted (icon: .volume_x)
    wireless (icon: .wifi)
    wired (icon: .ethernet_port)
    offline (icon: .wifi_off)
    battery (icon: .battery)
    charging (icon: .battery_charging)
}

fn volume_reading(sound: device.Sound, volume: Float) -> Text {
    // Rounded, not cut: a level of 0.65 is 65%.
    let percent = (volume * 100.0 + 0.5).to_int()
    if sound.muted { std.say("Volume, muted") } else { std.say("Volume, {percent}%") }
}

fn volume_glyph(sound: device.Sound) -> StatusGlyph {
    if sound.muted { StatusGlyph.muted } else { StatusGlyph.sound }
}

fn connection_reading(joined: device.Link) -> Text {
    if joined.kind == .wifi {
        if let called = joined.name { std.say("Wi-Fi, {called}") } else { std.say("Wi-Fi") }
    } else if joined.kind == .wired {
        if let called = joined.name { std.say("Wired, {called}") } else { std.say("Wired") }
    } else { std.say("Offline") }
}

fn connection_glyph(joined: device.Link) -> StatusGlyph {
    if joined.kind == .wifi {
        StatusGlyph.wireless
    } else if joined.kind == .wired { StatusGlyph.wired } else { StatusGlyph.offline }
}

fn battery_glyph(b: device.Battery) -> StatusGlyph {
    if b.state == "charging" or b.state == "pending-charge" {
        StatusGlyph.charging
    } else { StatusGlyph.battery }
}

/// A compact bar keeps the connection and the charge, what a glance looks for; the sound is a
/// key away and a press on the others opens it.
view volume_status() {
    let sound = device.sound
    if let volume = sound.volume {
        ui.Button(
            volume_reading(sound, volume),
            icon: volume_glyph(sound).icon(),
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            on press: device.show_surface(device.overlays, surface: "quick-settings")
        }
    }
}

/// The connection the machine's traffic leaves on: Wi-Fi under its network's name, a cable, or
/// offline; nothing on a device that publishes no connection at all.
view network_status() {
    let link = device.network.link
    if let joined = link {
        ui.Button(
            connection_reading(joined),
            icon: connection_glyph(joined).icon(),
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            on press: device.show_surface(device.overlays, surface: "quick-settings")
        }
    }
}

/// Whether what a person puts in their workspaces' folders on this computer has reached the
/// server keeping each workspace: the glyph of the folder that needs the person most, named in
/// full for assistive technology, opening every folder's state. Files that never reach the server
/// while the person believes they did are lost when this computer is, so a folder that is not in
/// sync says so here, where the person looks, and why. Nothing while this computer keeps no
/// folder.
view sync_status() {
    let folders = device.folders.folders
    if let first = folders.first() {
        let shown = needing_most(folders) ?? first
        let f = shown
        ui.MenuButton(
            folder_line(f),
            icon: if f.waiting or f.state == "waiting-for-holder" {
                .hourglass
            } else if f.state == "stuck" {
                .triangle_alert
            } else if f.state == "sending" {
                .refresh
            } else if f.state == "content-going-out" {
                .upload
            } else if f.state == "paused" {
                .pause
            } else if f.state == "opening" or f.state == "waiting-for-workspace" {
                .hourglass
            } else { .cloud },
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            for f in folders {
                ui.MenuItem(
                    folder_line(f),
                    icon: if f.waiting or f.state == "waiting-for-holder" {
                        .hourglass
                    } else if f.state == "stuck" {
                        .triangle_alert
                    } else if f.state == "sending" {
                        .refresh
                    } else if f.state == "content-going-out" {
                        .upload
                    } else if f.state == "paused" {
                        .pause
                    } else if f.state == "opening" or f.state == "waiting-for-workspace" {
                        .hourglass
                    } else { .cloud },
                ) {
                    on choose: session.open_app(app: "so.tilo.file-explorer")
                }
            }
        }
    }
}

/// Whether a folder needs the person to look: its changes wait, it is paused, or it waits for
/// this computer's files service. A phone's bar keeps the folders' glyph only then; the folders
/// that are in sync or sending need no glance.
fn folders_need_person(folders: List<device.Folder>) -> Bool {
    return folders.any(f -> f.state == "stuck" or f.state == "paused" or f.waiting)
}

/// The folder a person most needs to hear about: one whose changes wait, then one waiting for
/// the files service, then one sending, then one whose files aren't all on the server yet, then
/// one whose files wait for a device that holds them, then one still opening.
fn needing_most(folders: List<device.Folder>) -> Option<device.Folder> {
    return folders.find(f -> f.state == "stuck")
        ?? folders.find(f -> f.waiting)
        ?? folders.find(f -> f.state == "sending")
        ?? folders.find(f -> f.state == "content-going-out")
        ?? folders.find(f -> f.state == "waiting-for-holder")
        ?? folders.find(f -> f.state == "opening" or f.state == "waiting-for-workspace")
}

/// Where a folder stands, in one sentence naming its workspace and the server keeping it.
fn folder_line(f: device.Folder) -> Text {
    let name = if f.name != "" { f.name } else { std.say("Your workspace") }
    let server = if f.server != "" { f.server } else { std.say("the server") }
    if f.waiting {
        std.say("{name} is waiting for this computer's files service")
    } else if f.state == "count-failed" {
        std.say("{name}: this computer couldn't count what it holds of it")
    } else if f.state == "counting" {
        std.say("{name} is counting what this computer holds of it")
    } else if f.state == "paused" {
        std.say("{name} is paused")
    } else if f.state == "waiting-for-workspace" {
        std.say("{name} hasn't reached this computer yet")
    } else if f.state == "opening" {
        std.say("{name} is waiting for {server}")
    } else if f.state == "stuck" {
        std.say("{name} isn't syncing: {stuck_reason(f, server)}")
    } else if f.state == "sending" {
        std.say("Sending changes in {name} to {server}")
    } else if f.state == "content-going-out" {
        // Files still going out to the server come first, and files waiting for a device that
        // holds them are said beside them: both are what the person needs to know.
        if f.content_waits {
            std.say(
                "Files in {name} wait for a device that holds them, and some aren't on {server} yet",
            )
        } else {
            std.say("Some files in {name} aren't on {server} yet")
        }
    } else if f.state == "waiting-for-holder" {
        std.say("Some files in {name} wait for a device that holds them")
    } else {
        std.say("{name} is in sync with {server}")
    }
}

/// Why a folder's changes wait, from the reason the folder gives, in this package's words.
fn stuck_reason(f: device.Folder, server: Text) -> Text {
    if f.stuck == "unsaved" {
        std.say(
            "this computer couldn't confirm your latest changes were saved to its disk. Restart it so it can check them and save again",
        )
    } else if f.stuck == "unopened" {
        std.say("{server} hasn't said which files it holds yet")
    } else if f.stuck == "unanswered" {
        std.say("{server} hasn't answered for some files yet")
    } else if f.stuck == "unarrived" {
        std.say("part of the file list hasn't arrived from {server} yet")
    } else if f.stuck == "ordered" {
        std.say("some changes wait for others to reach {server} first")
    } else if f.stuck == "refused" and f.refused == "history-full" {
        std.say("{server} has no room for more changes yet; they're kept here until it has")
    } else if f.stuck == "refused" and f.refused == "not-permitted" {
        std.say("the workspace doesn't let you make some of these changes; ask one of its owners")
    } else if f.stuck == "refused" and f.refused == "unanswered" {
        std.say("{server} isn't answering; changes are sent again shortly")
    } else if f.stuck == "refused" {
        std.say("{server} didn't take some changes; they're sent again shortly")
    } else if f.stuck == "lacking" {
        std.say("some files' details are on neither this computer nor {server}")
    } else {
        std.say("some changes haven't reached {server} yet; sending them again")
    }
}

/// The pack's charge as a percentage beside the battery, its glyph the charging battery while
/// the pack takes charge (or waits for it) and the plain battery otherwise. It is the power
/// service's own state, not whether the machine happens to run on the pack, and nothing on a
/// machine with no battery. A compact bar shows the glyph alone. The glyph says the charging,
/// so the reading is the charge alone and the name assistive technology hears says both.
view battery_status(compact: Bool) {
    let b = device.battery
    if b.present {
        let charging = b.state == "charging" or b.state == "pending-charge"
        let name = if charging { "{b.percentage}%, charging" } else { "{b.percentage}%" }
        ui.Button(
            "{b.percentage}%",
            accessible_name: name,
            icon: battery_glyph(b).icon(),
            icon_only: compact,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            on press: device.show_surface(device.overlays, surface: "quick-settings")
        }
    }
}

/// The notifications: an icon button named with what it shows ("Notifications", how many are
/// unread, or that they are silenced), with the count on the bell's corner. Pressing it opens
/// the notification centre, or closes it while it is up: the bell is what it is named for, and
/// the quick settings are the sound's, the connection's and the battery's own, beside it.
///
/// The count is the button's own (`count:`): it stands on the bell's top trailing corner and
/// wholly inside the button's face, so the bar's own edge never cuts it and it covers neither
/// the bell nor the control beside it.
view bell(with_time: Bool, editing: Text) {
    let quiet = (device.notifications.quiet ?? "") != ""
    let name = if quiet { "Notifications silenced" } else { "Notifications" }
    let waiting = unread()
    let asked = asked_count()
    let label = if asked == 1 {
        "{name}, 1 question waiting"
    } else if asked > 1 {
        "{name}, {asked} questions waiting"
    } else if waiting == 0 {
        name
    } else if waiting == 1 { "{name}, 1 unread" } else { "{name}, {waiting} unread" }
    ui.Button(
        if with_time { device.time.clock } else { label },
        description: if with_time { label },
        icon: if quiet { .bell_off } else { .bell },
        icon_only: not with_time,
        role: if with_time { .plain } else { .bar },
        size: if with_time or shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
        count: waiting + asked,
        toggled: if editing != "" {
            shell.editing == "bar" and shell.editing_shortcut == editing
        },
    ) {
        on press: if editing != "" {
            edit_desktop(shell, "bar", editing)
        } else {
            device.show_surface(device.overlays, surface: "centre")
        }
    }
}
