/// The shell: what this device shows. The person's bar across the top edge its settings name,
/// the dock on its own edge, and one surface over the windows at a time: the overview, the
/// switcher, search and launching, the notifications and the workspaces. Which
/// one is up is the session's (`device.overlays.here`), so the shell re-runs when it changes and nothing else
/// moves while the shell is at rest.
///
/// The bar and the dock are `ui.Chrome` bodies made of the theme's material for the style the
/// person picked (`bar_finish`, `dock_finish`): the theme's glass, let through and blurred over
/// the windows, or that same glass made calm, opaque with every light off — so a theme's material
/// and not the view decides what either is made of. Edge to edge and square at the `full` fit,
/// an inset rounded body at the floating one. Every surface is drawn
/// over them, so the bar stays reachable and a press outside a surface closes it, as the
/// session's chrome decides. Nothing here draws a window: the windows are the
/// compositor's, behind this view.
///
/// The shell, with the layout `front` filling the room between its bar and its foot, as the
/// style the person chose shows it (`screen`): the dock stands over that room on its own edge,
/// as the chrome's does, so a window takes the height the shell gives it rather than stopping
/// short of the dock. On a compact output that room is a phone's, too little for a window's bar to lose to a
/// floating dock, so the dock takes its own room at the foot instead and the window fills what
/// is left.
///
/// The switcher is a panel over the windows rather than a page of them: it takes that room and
/// centres itself there, where the surfaces that go on past a display are given the same room
/// as a page that scrolls. Until the session says its walk outlasted a flick
/// (`switcher_revealed`) the shell is the one at rest, so a flick between two windows shows
/// nothing over either.
///
/// `traditional` makes this the traditional desktop's chrome: its bar lists the window in
/// front's actions, and its own bar is drawn (`top_bar`). The desktop style passes it.
template view shell_around(
    front: Option<Layout>,
    traditional: Bool,
    shared: Option<LayoutStrip>,
    strip_footer: Bool,
    content: View,
) {
    let s = shell
    // Measure at the screen. A floating dock hugs its icons, so measuring
    // inside it would shrink the next frame to fit the previous one.
    let dock_span = if s.dock_edge == .left or s.dock_edge == .right {
        space.height * space.rem - device.room.y
    } else { space.width * space.rem }
    let dock_width = if space.compact { space.width * space.rem } else { 0.0 }
    // A dock that stays in sight takes its own room at the foot, so the windows stop at its top
    // edge rather than running under it. One that hides itself (auto-hide, or reached for at the
    // edge) floats over them until the person brings it out.
    let reserves = front != .none and dock_reserves_space(s, space.compact)
    let dock_takes_room = reserves and (s.dock_edge == .bottom or s.dock_edge == .top)
    let side_takes_room = reserves and (s.dock_edge == .left or s.dock_edge == .right)
    // Both side shelves take at least 76 points each, including their
    // touch targets and insets. Below a 288-point document, lay the
    // additional shelves out together below it, keeping the main dock fixed.
    let sides = s.docks.filter(d -> d.edge == .left or d.edge == .right)
    let fold_sides = fold_side_docks(s, dock_width)
    let beside: List<ExtraDock> = if fold_sides { [] } else { sides }
    // Share the floating dock's ground when both groups fit. Keep
    // navigation outside its scroll lane so it never scrolls offscreen.
    let strip_room = if strip_footer
        and dock_takes_room
        and s.dock_edge == .bottom
        and s.dock_fit == .floating
        and s.editing == "" {
        strip_footer_room(s, dock_span, space.rem, space.compact)
    } else { 0.0 }
    layers {
        // The shell's wallpaper, covering the whole shell under the windows and the bar: the
        // picture the person chose, or the shell's own gradient where it shows none.
        ui.Backdrop()
        // Make room for the lifted icon and its badge at rest, so hovering
        // never moves the window. A separate footer already provides that gap.
        // On a phone the fitted dock already has an inset on each side.
        let lifting = dock_takes_room
            and not space.compact
            and s.dock_edge == .bottom
            and s.dock_fit == .floating
            and s.dock_zoom
            and s.dock_zoom_amount > 0.0
            and (not strip_footer or strip_room > 0.0)
            and space.height * space.rem >= 480.0
        stack(gap: if lifting { .group } else { .tight }, fill) {
            // The canvas has its own ground. Meet a full bar directly so a strip of
            // wallpaper never separates it from the grid. A shelf above the canvas
            // still needs clearance for its tiles.
            let flush = frames_style()
                and s.bar_fit == .full
                and not (dock_takes_room and s.dock_edge == .top)
                and not s.docks.any(d -> d.edge == .top)
            stack(
                gap: if flush {
                    .none
                } else if bar_shows(s) and s.bar_fit != .full { .related } else { .sibling },
                fill,
            ) {
                if bar_shows(s) and s.bar_edge == .top {
                    bar_on_edge(s, traditional, shared)
                }
                if dock_takes_room and s.dock_edge == .top {
                    row(
                        distribute: .center,
                        align: .center,
                        padding: if s.dock_fit == .floating { .related } else { .none },
                    ) {
                        dock_ground(s, .top, dock_width, dock_span, 0.0)
                    }
                }
                if let d = s.docks.find(d -> d.edge == .top) {
                    extra_dock(s, d, dock_width, false)
                }
                if side_takes_room or not beside.is_empty() {
                    // The dock takes its own column beside the band, so nothing of the page
                    // stands under it. Its body keeps the band it rests in, so an item that
                    // magnifies grows over the page without moving it.
                    row(fill, gap: if space.compact { .tight } else { .sibling }) {
                        if let d = beside.find(d -> d.edge == .left) {
                            extra_dock(s, d, dock_width, false)
                        } else if side_takes_room and s.dock_edge == .left {
                            side_dock(s, .left, dock_width, dock_span)
                        }
                        band {
                            content
                        }
                        if let d = beside.find(d -> d.edge == .right) {
                            extra_dock(s, d, dock_width, false)
                        } else if side_takes_room and s.dock_edge == .right {
                            side_dock(s, .right, dock_width, dock_span)
                        }
                    }
                } else {
                    band {
                        content
                    }
                }
                if bar_shows(s) and s.bar_edge != .top {
                    bar_on_edge(s, traditional, shared)
                }
            }
            if fold_sides and not join_side_docks(s, dock_width) {
                let lane = dock_width / sides.len().max(1).to_float()
                row(gap: .none, align: .center) {
                    for edge in [Edge.left, Edge.right] {
                        if let d = sides.find(d -> d.edge == edge) {
                            stack(min: lane * 1dp, max: lane * 1dp, gap: .none) {
                                extra_dock(s, d, lane, true)
                            }
                        }
                    }
                }
            }
            if strip_footer and strip_room == 0.0 {
                if let a = front {
                    strip_count(a, bar_shows(s), false, dock_width >= 200.0 + 5.0 * space.rem)
                }
            }
            if let d = s.docks.find(d -> d.edge == .bottom) {
                extra_dock(s, d, dock_width, false)
            }
            if dock_takes_room and s.dock_edge == .bottom {
                // The dock's own height, under the band: `fill` here would share the shell's
                // height between the dock and the windows.
                row(
                    align: .center,
                    distribute: .center,
                    padding: if s.dock_fit == .floating { .related } else { .none },
                ) {
                    dock_ground(s, .bottom, dock_width, dock_span, strip_room)
                }
            }
        }
        // Quick settings beside the caret that asked for it: it stands over the whole shell, at
        // the room the session settled clear of the line the person types on.
        if device.overlays.here == "quick-settings" {
            if let p = device.overlays.place {
                stack(at: .top_leading, x: p.x, y: p.y, height: p.h * 1dp) {
                    quick_settings_panel(fill_height: true, compact: space.compact)
                }
            }
        }
        if dock_shows(s)
            and not dock_takes_room
            and (not side_takes_room or s.dock_edge == .bottom or s.dock_edge == .top) {
            if s.dock_edge == .bottom {
                row(
                    at: .bottom,
                    fill,
                    align: .center,
                    distribute: if frames_style() and s.dock_fit == .floating {
                        .start
                    } else { .center },
                    padding: if s.dock_fit == .floating { .related } else { .none },
                ) {
                    dock_ground(s, .bottom, dock_width, dock_span, 0.0)
                }
            } else if s.dock_edge == .top {
                row(
                    at: .top,
                    fill,
                    align: .center,
                    distribute: .center,
                    padding: if s.dock_fit == .floating { .related } else { .none },
                ) {
                    dock_ground(s, .top, dock_width, dock_span, 0.0)
                }
            } else if s.dock_edge == .left {
                // A dock at a leading or trailing edge hugs its own width: the layer
                // sits at that edge (`at: .leading`), centred up it, and a `fill` here would
                // span the whole screen and centre the dock on it instead.
                stack(
                    at: .leading,
                    align: .center,
                    padding: if s.dock_fit == .floating { .related } else { .none },
                ) {
                    dock_ground(s, .left, 0.0, dock_span, 0.0)
                }
            } else {
                stack(
                    at: .trailing,
                    align: .center,
                    padding: if s.dock_fit == .floating { .related } else { .none },
                ) {
                    dock_ground(s, .right, 0.0, dock_span, 0.0)
                }
            }
        }
        // Who is here on a phone: the sheet fills the shell's own room and stands at its foot,
        // over the dock's band, where a sheet in the band under the bar would stop above it.
        if device.overlays.here == "people" and space.compact and sheet_here() {
            people(fill)
        }
        // The hardware keys' answer stands over all of it, windows included, at the foot of the
        // screen (the top while the person types along the foot of this one), for the moment
        // after the last key, on the displays it is about. The call carries the anchor: a view
        // call is a layer of its own, so where it stands is the caller's to say, not the view's
        // root.
        if osd_here() {
            osd_readout(at: if osd_at_top() { .top } else { .bottom })
        }
        // A tablet pad's map, while the person holds the button that shows it: over everything
        // and in the way of nothing, so the pen goes on drawing where it was.
        pad_map_card()
        // The keys a held Super reaches, said over everything and in the way of nothing: a
        // picture, so the chord the person is reaching for still runs.
        if let p = device.overlays.peek {
            peek_card(p)
        }
        // Reporting a problem takes the whole screen: the windows stand as cards and the person
        // picks what the report is about, so the picker takes the pointer until it is answered.
        if s.reporting {
            report_picker()
        }
        // `show-strips` asks for the strips list, as the strip switcher does: it stands at the
        // shell's leading edge while it is asked for, and choosing a strip closes it.
        if device.overlays.strips_open {
            stack(at: .leading, align: .center, padding: .related) {
                strips_list()
            }
        }
        // A sheet can replace the window band entirely. Keep its feedback above it.
        if device.said.text != "" and device.overlays.here != "" and device.overlays.here != "none" {
            pass_notice(at: .bottom)
        }
        // Which screen is which, on each screen, for the moment after Settings was asked.
        identify_card()
        // A question a press on the shell's own surfaces asked, beside the control it pressed:
        // over the bar, the dock, quick settings and whatever surface stands over them, so the
        // person answers it where they are looking.
        asked_over_shell()
        // A risky display change's question, over everything and on every screen.
        display_confirm_sheet()
        // Logging out or shutting down while an app holds unsaved work, over everything.
        power_hold_sheet()
    }
}

/// The band under the bar: the style's own places, or the surface standing over them.
template view band(content: View) {
    // A sheet standing on another display leaves this one as it rests.
    let resting = device.overlays.here == ""
        or device.overlays.here == "none"
        or device.overlays.here == "switcher" and not device.overlays.switcher_revealed
        or not sheet_here()
    if device.overlays.here == "emoji" {
        // The picker stands over the windows: this layer draws nothing of the style, so
        // the windows stay live behind its card, which is the only thing that takes the
        // keys and the pointer while it is up.
        layers(fill) {
            emoji_card()
        }
    } else if device.overlays.here == "displays" and sheet_here() {
        // The Super+P display sheet stands over the windows, where the desktop appears.
        display_sheet()
    } else if device.overlays.here == "shortcut-guide" and sheet_here() {
        // The shortcut guide stands over the windows, the keys the person asked about.
        keyboard_shortcuts_sheet()
    } else if device.overlays.here == "dictation" and sheet_here() {
        // The dictation card stands over the field the person types in, which keeps the
        // keyboard.
        dictation_card()
    } else if device.overlays.here == "workspace-directory" and sheet_here() {
        // "Join a workspace…" stands over the windows, a question the person asked.
        directory_sheet()
    } else if device.overlays.here == "invite" and sheet_here() {
        // "Invite people" stands over the windows of the workspace it invites into.
        invite_sheet()
    } else if device.overlays.here == "workspace-settings" and sheet_here() {
        // Workspace settings stand over the windows of the workspace they look after.
        workspace_settings_sheet()
    } else if device.overlays.here == "unreachable" {
        // A page of the person's own desktop whose devices did not answer: what it says stands
        // where the windows would, and nothing of this computer's stands in their place.
        unreachable_sheet()
    } else if device.overlays.here == "about" {
        // The About sheet stands over the windows, a question the person asked.
        about_sheet()
    } else if device.overlays.here == "power" {
        // The power menu hangs under the bar's trailing end, over the windows the person was
        // working in — and the question a row asks rises over it, as over any other surface.
        over_band {
            power_sheet()
        }
    } else if device.overlays.here == "peek" {
        // The keys a held Super reaches stand over the windows. The shell's own work
        // stays behind them, so nothing of the style is drawn here; the card itself
        // stands over everything in `shell_around`.
        banners_over(roomy: not (space.compact or space.width < 44.0))
    } else if device.overlays.here == "people" {
        // Who is here is a panel over the windows the person works in: the style's places
        // stay where they were under it, so their windows stay in sight, and the others'
        // pointers over them say where each person is while the roster lists them. The
        // panel stands in the band's own scroll, as every surface of the shell's does: a
        // press on the bar is the bar's, never one off the panel. On a phone it stands at the
        // shell's own foot instead (`shell_around`): the band ends above the dock's band, and
        // a sheet there would stop short of the edge the person reaches for.
        over_band {
            layers(fill) {
                content
                if not space.compact {
                    scroll(fill) {
                        surface(fill)
                    }
                }
            }
        }
    } else {
        // The band's page: what rests on it, or the surface standing over it. One stage,
        // so a surface opens and closes with the shared motion rather than appearing and
        // vanishing at once. What the style shows keeps the whole band under the bar, and
        // the banner floats over it: a notice rising never moves what the person had on
        // screen.
        over_band {
            layers(fill, transition: .cross_fade) {
                // Keep the same places under a utility panel, including
                // the focused editor and the scroll position of its text.
                if resting
                    or device.overlays.here == "quick-settings"
                    or device.overlays.here == "centre" {
                    content
                    if not resting {
                        if device.overlays.here == "centre" {
                            notices(fill)
                        } else if device.overlays.place == .none {
                            quick_settings(fill)
                        }
                    }
                } else if device.overlays.here == "switcher" {
                    surface(fill)
                } else if device.overlays.here == "launcher" {
                    // The launcher is a page over the places, which stay laid out under it: each
                    // window keeps its well, and with it its place on the display, while the person
                    // searches, so the window a row acts on is there as the launcher goes.
                    layers(fill) {
                        content
                        scroll(fill) {
                            surface(fill)
                        }
                    }
                } else if device.overlays.here == "history" {
                    // History is a panel at an edge: the band's own
                    // height reaches them and their bodies scroll what does not fit. A
                    // scroll around a panel would grow it to its content instead, past the
                    // band it stands in.
                    surface(fill)
                } else {
                    // A surface of the shell's own over the places, as a page: the overview
                    // and the workspaces scroll as a page does.
                    scroll(fill) {
                        surface()
                    }
                }
            }
        }
    }
}

/// A dock up a side edge, in the column it takes beside the band: its body keeps the band it
/// rests in, so a magnified item grows over the page rather than moving it, and a floating dock
/// stands the theme's gap in from the screen's edge.
view side_dock(s: Shell, edge: Edge, compact_width: Float, span: Float) {
    // Its own width, under the same rule as the dock on the foot's height: a row fills its
    // parent's width by default, so beside the band it would take half the display and leave
    // the page half its room. `fill: 0` keeps it at the dock's own band, and a full dock takes
    // the edge's width from `dock_ground` itself.
    // The room it keeps from the page is the room a dock on the foot keeps: one gap between the
    // two bands, its own inset counted once. `gap: .none` with the `tight` inset is that gap.
    row(
        fill: 0,
        gap: .none,
        align: .stretch,
        padding: if s.dock_fit == .floating { .tight } else { .none },
    ) {
        // Centre the dock and bar inset in the available band. Both spacers
        // collapse before the shortcuts start scrolling.
        layers(fill) {
            stack(fill, gap: .none) {
                spacer(fill)
                dock_ground(s, edge, compact_width, span, 0.0)
                stack(height: device.room.y * 1dp) {
                }
                spacer(fill)
            }
        }
    }
}

/// The passing notice: what happened, and the buttons that still act on it (Undo after a close),
/// in the floating material over the shell's foot. A press on a button is the session's own
/// notice action, so the shell, a script and an agent press the same one. Its glyph and colour say
/// what kind it is: an ordinary word, a success, a warning or a failure.
view pass_notice() {
    stack(
        max: 32rem,
        fill: if space.compact { 1 } else { 0 },
        padding: if space.compact { .related } else { .group },
    ) {
        ui.Card {
            row(gap: .related, align: .center) {
                ui.Icon(
                    if device.said.kind == "success" {
                        .circle_check
                    } else if device.said.kind == "warning" {
                        .triangle_alert
                    } else if device.said.kind == "error" { .circle_alert } else { .info },
                    tone: if device.said.kind == "success" {
                        .success
                    } else if device.said.kind == "warning" {
                        .warning
                    } else if device.said.kind == "error" { .danger } else { .info },
                )
                stack(fill) {
                    ui.Text(device.said.text, role: .label, lines: 3, truncate)
                }
                // A notice carries at most two buttons (Undo after a close, and one more): the same
                // cap the session keeps, written out so a style copy of the shell compiles the same.
                if let first = device.said.actions.first() {
                    ui.Button(first.name, icon: first.icon, role: .plain) {
                        on press: device.press_notice(device.said, action: first.id)
                    }
                }
                if let second = device.said.actions.at(1) {
                    ui.Button(second.name, icon: second.icon, role: .plain) {
                        on press: device.press_notice(device.said, action: second.id)
                    }
                }
                ui.Button("Dismiss", icon: .x, icon_only: true, role: .plain) {
                    on press: device.hide(device.said)
                }
            }
        }
    }
}

/// The room between the bar and the foot that the layout gets: how wide the shell's
/// bar lists actions decides whether each frame's own bar gives way to it (`bar_lists_actions`).
fn shell_lists(traditional: Bool, roomy: Bool) -> Bool {
    bar_lists_actions_for(shell, roomy, traditional)
}

/// The shell the person's style draws its places through, with `traditional` for the desktop
/// style's chrome and `body` the places: every style that shows the layout beside the
/// shell's bar and dock draws through this, so no style repeats the chrome.
template view style_shell(a: Layout, traditional: Bool, body: View) {
    shell_around(a, traditional, .none, false, body)
}

/// Strips
///
/// The person's places as windows in rows and strips, scrolled sideways (`strips_view`).
view strips(a: Layout) {
    let lists = shell_lists(false, space.width_class == .expanded or space.width_class == .wide)
    let shared = shared_bar_strip(a, space.width)
    let steps_in_bar = strip_steps_in_bar(shell, space.width_class == .wide)
    layers(fill) {
        shell_around(a, false, shared, not steps_in_bar) {
            strips_view(a, lists, shared?.row ?? "", fill)
        }
        // The floating windows stand on the display where the layout keeps them, over the rows.
        for s in floating_strips(a) {
            stack(
                at: .top_leading,
                x: s.float_x.to_float(),
                y: s.float_y.to_float(),
                min: s.float_width.to_float() * 1dp,
                max: s.float_width.to_float() * 1dp,
                height: s.float_height.to_float() * 1dp,
            ) {
                strip_window(a, s, lists, "", fill)
            }
        }
    }
}

/// Frames
///
/// The places at points on a pannable, zoomable canvas, each in its own frame.
view frames(a: Layout) {
    let lists = shell_lists(false, space.width_class == .expanded or space.width_class == .wide)
    style_shell(a, false) {
        canvas(a, "Canvas", true, lists, fill)
    }
}

/// Frameless
///
/// The places at points, each drawn as its own view shown as content.
view frameless(a: Layout) {
    style_shell(a, false) {
        canvas(a, "Frameless", false, false, fill)
    }
}

/// Desktop
///
/// Frames floating over the shell under the traditional bar, the focused window's commands in it,
/// on a roomy display; a compact output shows the window in front alone in the shell's own
/// chrome, as a phone does.
view desktop(a: Layout) {
    let lists = shell_lists(true, space.width_class == .expanded or space.width_class == .wide)
    style_shell(a, true) {
        layers(fill) {
            if space.compact {
                front_window(a, lists, fill)
            } else {
                traditional_desktop(a, lists, fill)
            }
            if not dock_shows(shell) and not minimized_here(a).is_empty() {
                row(at: .bottom, distribute: .center, padding: .related) {
                    ui.MenuButton("Restore window", icon: .app_window) {
                        for p in minimized_here(a) {
                            ui.MenuItem(place_title(p)) {
                                on choose: restore_window(shell, p.key)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The style the person shows, as the session found it (`Viewing.style`, a package and a
/// view): the strips when their document names none, so a shell that has never picked one opens.
fn style_of(v: Viewing) -> Text {
    if v.style != "" { v.style } else { "so.tilo.shell:strips" }
}

/// The dock's ground on `edge`: the theme's material for the style the person picked, edge to
/// edge along a top or a foot and inset with rounded corners on a floating dock, which `edge`
/// as `ui.Chrome` names it. What stands on it is the dock's own run (`dock`).
view dock_ground(s: Shell, edge: Edge, compact_width: Float, span: Float, strip_room: Float) {
    // A lone launcher has its own coloured face. Keep the same resize targets,
    // context menu and hover geometry when it gains a neighbour or enters edit mode.
    let alone = strip_room == 0.0
        and s.dock_fit == .floating
        and s.dock_look == .tiles
        and s.editing == ""
        and frames_style()
        and not (s.dock_running and device.windows.all.any(w -> not w.elsewhere))
        and saved_shortcuts(s, .none).filter(i -> i.pinned or s.dock_running).map(i -> i.key)
            == ["launcher"]
    if edge == .top or edge == .bottom {
        ui.Chrome(
            name: "Dock",
            selected: s.editing == "dock",
            shape: if s.dock_fit == .full { .square } else { .rounded },
            edge: if edge == .top { .top } else { .bottom },
            material: if s.dock_finish == .translucent { .glass } else { .calm },
            reserve: true,
            bare: alone,
            fill: if s.dock_fit == .full { 1 } else { 0 },
        ) {
            if strip_room > 0.0 {
                row(gap: .related, align: .center) {
                    dock(s, compact_width, span)
                    strip_count(
                        layout,
                        bar_shows(s),
                        true,
                        compact_width > 0.0 and strip_room >= 5.0 * space.rem,
                    )
                }
            } else {
                dock(s, compact_width, span)
            }
        }
    } else {
        ui.Chrome(
            name: "Dock",
            selected: s.editing == "dock",
            shape: if s.dock_fit == .full { .square } else { .rounded },
            edge: if edge == .left { .leading } else { .trailing },
            material: if s.dock_finish == .translucent { .glass } else { .calm },
            reserve: true,
            bare: alone,
        ) {
            dock(s, compact_width, span)
        }
    }
}

/// The top bar on the edge it rides: the whole width with its parts spread along it at the `full`
/// fit, or an inset run centred on the edge at the floating one, where it covers less of what is
/// under it. Its ground is the theme's material for the bar's style either way; how much of the
/// output it spans is what its fit says. `traditional` draws the desktop style's bar, which lists
/// the window in front's commands (`top_bar`).
view bar_on_edge(s: Shell, traditional: Bool, shared: Option<LayoutStrip>) {
    let on_top = s.bar_edge == .top
    // The stack holds the bar at its own height: the bar fills the shell's width, and takes no
    // share of its height, so the shell's windows get the room the bar leaves.
    stack {
        if s.bar_fit == .full and on_top {
            row(at: .top, align: .center) {
                ui.Chrome(
                    name: bar_name(s.bar_edge),
                    selected: s.editing == "bar",
                    shape: .square,
                    edge: .top,
                    material: if s.bar_finish == .translucent { .glass } else { .calm },
                    fill,
                ) {
                    top_bar(traditional, shared)
                }
            }
        } else if s.bar_fit == .full {
            row(at: .bottom, align: .center) {
                ui.Chrome(
                    name: bar_name(s.bar_edge),
                    selected: s.editing == "bar",
                    shape: .square,
                    edge: .bottom,
                    material: if s.bar_finish == .translucent { .glass } else { .calm },
                    fill,
                ) {
                    top_bar(traditional, shared)
                }
            }
        } else if on_top {
            row(at: .top, align: .center, padding: .related) {
                ui.Chrome(
                    name: bar_name(s.bar_edge),
                    selected: s.editing == "bar",
                    shape: .rounded,
                    edge: .top,
                    material: if s.bar_finish == .translucent { .glass } else { .calm },
                ) {
                    top_bar(traditional, shared)
                }
            }
        } else {
            row(at: .bottom, align: .center, padding: .related) {
                ui.Chrome(
                    name: bar_name(s.bar_edge),
                    selected: s.editing == "bar",
                    shape: .rounded,
                    edge: .bottom,
                    material: if s.bar_finish == .translucent { .glass } else { .calm },
                ) {
                    top_bar(traditional, shared)
                }
            }
        }
    }
}

/// The bar's parts in the person's order, as the run the person reorders by dragging a part:
/// what the shell's bar and a window's own bar both draw. The traditional desktop shows its
/// own bar instead (`traditional.tl`), where the focused window's commands stand beside the
/// parts the person chose, so a person picks between the two by picking the style.
///
/// `traditional` is the desktop style's chrome: its bar lists the focused window's commands
/// whatever the chrome's own preset, so `top_bar` draws `traditional_bar`.
view top_bar(traditional: Bool, shared: Option<LayoutStrip>) {
    // A display that is not the one in use carries the compact bar, whichever style the person
    // picked: its traditional bar lists the focused window's commands, which are the commands of
    // the window the person is working in, on the display they are working on.
    if shell.editing != "" and not space.compact {
        row(fill, align: .center, gap: .related) {
            editor_handle(shell, "bar", viewing.id(), bar_name(shell.bar_edge))
            if (traditional or bar_is_traditional(shell)) and on_primary() {
                traditional_bar(fill)
            } else {
                bar(.none, fill)
            }
        }
    } else if (traditional or bar_is_traditional(shell)) and on_primary() {
        traditional_bar()
    } else {
        bar(shared)
    }
}

/// What the shell shows in its band, with the banners a notice rose as over it: the style's own
/// places, or the surface standing over them. A notice reaches a person wherever they are, so a
/// surface does not hold one back.
template view over_band(body: View) {
    layers(fill) {
        body
        // While the person follows someone, their colour runs round the room the windows stand
        // in, over the windows: whose view this is, all the way round.
        ui.FollowFrame(followed_colour(), fill)
        // What is live and stands as a card, over the windows and under a banner rising.
        // The band is the display's width, which the cards' own view cannot see: a phone takes
        // one card across under the bar.
        live_cards(compact: space.compact, fill)
        // Who is here, kept on screen at an edge of the band, where the person works: never on a
        // phone, where it would stand over the one window there is.
        if not space.compact {
            kept_people()
        }
        banners_over(roomy: not (space.compact or space.width < 44.0))
        // Keep Undo inside the space between the user's bars and docks. A revealed
        // auto-hide dock shares this space, so use the opposite edge while it is up.
        if device.said.text != "" and (device.overlays.here == "" or device.overlays.here == "none") {
            let above = shell.dock_edge == .bottom
                and dock_shows(shell)
                and not dock_reserves_space(shell, space.compact)
            pass_notice(at: if above { .top } else { .bottom })
        }
    }
}

/// The banners a notice rose as, floated over the band: the style's own places at rest, or the
/// surface standing over them (the launcher, the switcher, quick settings, the centre). The emoji
/// picker and the About sheet keep the screen: they are the answer to something the person just
/// asked, and stand over this in `shell_around`.
///
/// A person with windows sees them through the compositor behind this, and who is here is in the
/// bar's own menu, so this adds nothing to the bar's band: with nothing to show it lays nothing
/// out and draws nothing. A banner is the display in use's: it rises in the corner of the screen
/// the person works on, a banner's width in from the edge the transient panels keep, and another
/// display shows none of it. A display too narrow for the corner (a phone) takes the card across
/// it, a phone's gutter in from either edge: `roomy` says the display keeps the corner, read
/// from the room the caller has, never this view's own.
view banners_over(roomy: Bool) {
    // The centre's list already offers every waiting question. A notice
    // open in full or a list on another screen leaves this corner available.
    let listed = device.overlays.here == "centre" and sheet_here() and reading_notice() == .none
    let questions = not listed and not asked_elsewhere().is_empty()
    let rising = questions or not standing_banners(device.notifications).is_empty()
    if rising and on_primary() {
        if not roomy {
            stack(at: .top, fill, padding: .sibling, motion: .standard) {
                banner(roomy: false, questions: questions)
            }
        } else {
            stack(at: .top_trailing, padding: .related, motion: .standard) {
                banner(roomy: true, questions: questions)
            }
        }
    }
    // A question put to the person about themselves, open, stands as its card under their own
    // avatar: what it asks, what answering brings and the two ways to put it off. Folded, it is
    // the dot on their face instead, and their card is where the question waits.
    if device.overlays.ask != "" and device.overlays.ask_open {
        stack(at: .top_trailing, padding: .group) {
            // A display too narrow for a card at a banner's width takes it across, as the
            // questions that rise with the banners do, so it never stands off the display.
            ui.FloatingPanel(width: if not space.compact { 360.0 }, fill: space.compact) {
                ask_card()
            }
        }
    }
}

/// The surface the person is in, at the place its kind shows: the launcher fills the room
/// under the bar, the overview and the workspaces fill it, and the centre sits at the
/// trailing edge. Every one of them stands the shell's gutter in from the
/// window's edge, where that window is narrow enough to have no page gutter of its own: a
/// surface is a panel over the windows, not a band of the window.
view surface() {
    // Who is here places itself: a panel at the bar's end on a desktop, a sheet at a phone's foot.
    // It stands in the shell's own room rather than in this padding, so its layer runs to the
    // edges the person reaches for.
    if device.overlays.here == "people" {
        people(fill)
    } else if device.overlays.here == "overview" {
        stack(padding: if space.compact { .section } else { .none }) {
            overview()
        }
    } else if device.overlays.here == "workspaces" {
        stack(padding: if space.compact { .section } else { .none }) {
            workspaces()
        }
    } else {
        stack(fill, padding: if space.compact { .section } else { .none }) {
            if device.overlays.here == "switcher" {
                switcher(fill)
            } else if device.overlays.here == "launcher" {
                launcher(fill)
            } else if device.overlays.here == "centre" {
                notices(fill)
            } else if device.overlays.here == "quick-settings" {
                quick_settings(fill)
            } else if device.overlays.here == "history" {
                history(fill)
            }
        }
    }
}

/// Whether the surface standing over the windows stands on this display. A sheet appears once,
/// in the room the session placed it on the display in use (`device.overlays.place`): only this
/// display draws it and takes its keys, and every other one rests as it was. A surface placed
/// beside a caret, and one with no place of its own, stands here.
fn sheet_here() -> Bool {
    if device.overlays.here == "quick-settings" {
        return true
    }
    if let p = device.overlays.place {
        let x = p.x + p.w / 2.0
        let y = p.y + p.h / 2.0
        let s = device.screen
        return s.connector == ""
            or x >= s.x.to_float()
                and x < (s.x + s.width).to_float()
                and y >= s.y.to_float()
                and y < (s.y + s.height).to_float()
    }
    return true
}

/// Reserve three touch targets, the localised counter and the shelf insets.
/// Bigger docks retain their full scrolling lane on a separate row.
fn strip_footer_room(s: Shell, span: Float, rem: Float, compact: Bool) -> Float {
    let rows = rows_of(layout, front_workspace()).len()
    let running = if s.dock_running { unfiled_running(s).len() } else { 0 }
    let tiles = s.dock_items.count(i -> i.pinned or s.dock_running) + running
    let pitch = 48.0 * s.dock_scale.max(1.0) + 12.0
    let grips = if compact { 0.0 } else { 48.0 }
    let counter = if rows < 100 { 3.0 } else { 7.0 }
    let room = span - tiles.to_float() * pitch - grips - 3.0 * 48.0 - 56.0
    if rows > 1 and room >= counter * rem { room } else { 0.0 }
}
