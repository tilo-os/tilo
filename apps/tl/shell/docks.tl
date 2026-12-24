/// The dock: a run of items on the edge the person set (the launcher, the apps and resources they
/// pinned, and the apps running now), each with its badge, and the ones that want the person
/// marked. It is a view of the person's `Shell` resource and of the layout; every change it offers
/// is one of `chrome.tl`'s actions.
///
/// The gesture is Rust (`ui.DragRun`, the toolkit's run): the person picks an item up, the
/// run shows where it will land, and letting go runs one action — `place_item` — which is
/// what an agent or a shortcut runs too, attributed and undone like any change.
///
/// Nothing at all while it is off or hidden for now (`dock_shows`: the person's `dock_shown`,
/// and when its `Showing` says). The ground sits in the view that places it on the output's
/// edge: edge to edge and square on the `full` fit, a rounded body inset from the edges on the
/// floating one, over what is under it. A dock on the top or bottom edge runs along that edge;
/// one on the leading or trailing edge stands up it.
view dock(s: Shell, compact_width: Float, span: Float) {
    if dock_shows(s) {
        if s.editing != "" and compact_width == 0.0 {
            if s.dock_edge == .left or s.dock_edge == .right {
                // Keep the shortcuts on their outer edge while the editor
                // handle stays at rest and the hovered tile grows inward.
                stack(align: if s.dock_edge == .left { .start } else { .end }) {
                    dock_run(s, compact_width, span)
                }
            } else if s.dock_fit == .full {
                dock_run(s, compact_width, span)
            } else {
                row(align: if s.dock_edge == .top { .start } else { .end }) {
                    dock_run(s, compact_width, span)
                }
            }
        } else {
            dock_run(s, compact_width, span)
        }
    }
}

fn dock_button_size(s: Shell, extra: Option<ExtraDock>) -> Size {
    if (extra?.look ?? s.dock_look) == .compact { .small } else { extra?.size ?? s.dock_size }
}

/// Side docks share the space left by a compact document. Keep a whole
/// touch target on each edge and let the inspector use the same allowance.
fn side_face(s: Shell, width: Float) -> Float {
    let paired = side_reserved(s, .left, true) and side_reserved(s, .right, true)
    let lane = (width - 288.0) / if paired { 2.0 } else { 1.0 }
    (lane - 32.0).max(48.0).min(96.0)
}

/// Fit both the main shelf and any additional shortcuts to a phone.
fn compact_shelf_scale(width: Float, count: Int, scale: Float) -> Float {
    let room = (width - 36.0) / count.max(1).to_float()
    scale.min(((room - 6.0) / 48.0).max(1.0))
}

/// Budget for the scaled tile and the gap between groups. Let the
/// gaps go before a restore tile pushes a shortcut past the scroll edge.
fn compact_shelf_tight(width: Float, count: Int, shown: Float) -> Bool {
    width - 36.0 < count.to_float() * (50.0 * shown + 8.0)
}

/// Positive travel points into the screen. The handle stays on the outside edge
/// while the tiles grow, so its own movement cannot feed back into the gesture.
fn grip_position(edge: Edge, x: Float, y: Float) -> Float {
    if edge == .left {
        x
    } else if edge == .right { 1.0 - x } else if edge == .top { y } else { 1.0 - y }
}

fn grip_size(origin: Float, edge: Edge, x: Float, y: Float) -> Float {
    let size = (origin + grip_position(edge, x, y)).max(0.8).min(2.0)
    (size * 100.0).round().to_float() / 100.0
}

/// A tap on the divider must not turn a fitted size into a fixed preference.
/// Ignore two pixels of travel at the resting size, including on the way back.
fn grip_moved(start: Float, face: Float, origin: Float, edge: Edge, x: Float, y: Float) -> Bool {
    let extent = (face * start).max(36.0)
    let travel = (origin + grip_position(edge, x, y) - start) * extent
    let size = grip_size(origin, edge, x, y)
    start == 0.0 or (travel > 2.0 or travel < -2.0) and size != start
}

action resize_dock(s: Shell, element: Text, origin: Float, x: Float, y: Float, start: Float = 0.0) (
    label: "Resize dock",
) {
    let extra = s.docks.find(d -> d.id() == element)
    let face = dock_face(dock_button_size(s, extra))
    let edge = extra?.edge ?? s.dock_edge
    if grip_moved(start, face, origin, edge, x, y) {
        if element == "dock" {
            s.dock_auto_fit = false
            s.dock_scale = grip_size(origin, edge, x, y)
            s.tuned = true
        } else if let d = extra {
            d.scale = grip_size(origin, edge, x, y)
        }
        // Switch inspectors only on release. Moving the panel during
        // capture could put a different control under the pointer.
        if s.editing != "" and s.editing != element and (element == "dock" or extra != .none) {
            edit_desktop(s, element)
        }
    }
}

fn dock_face(size: Size) -> Float {
    if size == .large { 40.0 } else if size == .regular { 32.0 } else { 26.0 }
}

/// The pair points in the directions the handle can be pulled.
fn resize_chevron(side: Bool, tip: Float, base: Float, ink: ui.Ink) -> List<ui.Shape> {
    [0.4, 0.6]
        .map(
            arm -> ui.Shape.line(
                x1: if side { base } else { arm },
                y1: if side { arm } else { base },
                x2: if side { tip } else { 0.5 },
                y2: if side { 0.5 } else { tip },
                stroke: ink,
                weight: .hairline,
            ),
        )
}

/// Only the release writes to the document. The drag preview belongs to this run.
view dock_grip(
    s: Shell,
    preview: State<Float>,
    extra: Option<ExtraDock> = .none,
    fitted: Float = 0.0,
    cap: Bool = false,
    solo: Bool = false,
) {
    state origin: Float = 0.0
    state start: Float = 0.0
    state hovered: Option<Int> = .none
    let element = if let d = extra { d.id() } else { "dock" }
    let edge = extra?.edge ?? s.dock_edge
    let side = edge == .left or edge == .right
    let scale = if fitted > 0.0 { fitted } else { extra?.scale ?? s.dock_scale }
    // A divider between groups, a short grip at each end of a single group.
    // Match the resting tiles on every edge. Magnification lifts only the
    // icons, while a resize moves the rails with the centre of the shelf.
    // In the editor, match the move handle at the other end. The
    // rails open along the resize axis, including on a side dock.
    let tool = s.editing != ""
    let breadth = if tool { 40.0 } else if solo { 6.0 } else if cap { 12.0 } else { 16.0 }
    // Both ends follow the size. Only the captured end opens its rails.
    let active = start > 0.0 and preview > 0.0
    let face = dock_face(dock_button_size(s, extra))
    let extent = (face * if preview > 0.0 { preview } else { scale }).max(36.0)
    let aimed = hovered != .none
    let ink = if active { ui.Ink.accent } else if aimed { ui.Ink.ink } else { ui.Ink.muted }
    let marks = if tool {
        // Keep the chevrons the same size as the icons grow. They open
        // on hover and travel a little further apart during a drag.
        let gap = if active { 7.0 } else if aimed { 5.0 } else { 3.0 }
        let base = gap / extent
        let tip = (gap + 4.0) / extent
        resize_chevron(side, 0.5 - tip, 0.5 - base, ink)
            + resize_chevron(side, 0.5 + tip, 0.5 + base, ink)
    } else {
        // Join the two rails into a single hairline at rest. Each owns
        // half the width so the mark opens without a double-painted seam.
        let thickness = if active { 2.0 } else if aimed { 1.5 } else if cap { 1.0 } else { 0.35 }
        let stroke = thickness / breadth
        let length = if active { 0.8 } else if aimed { 0.6 } else if cap { 0.26 } else { 0.56 }
        let split = if solo {
            if active { 0.28 } else if aimed { 0.22 } else { 0.0 }
        } else if active { 0.17 } else if aimed { 0.12 } else { stroke / 2.0 }
        [-1.0, 1.0]
            .map(
                i -> ui.Shape.rect(
                    x: if side { (1.0 - length) / 2.0 } else { 0.5 + i * split - stroke / 2.0 },
                    y: if side { 0.5 + i * split - stroke / 2.0 } else { (1.0 - length) / 2.0 },
                    w: if side { length } else { stroke },
                    h: if side { stroke } else { length },
                    round: if active or aimed { 0.5 } else { 0.0 },
                    fill: if cap and not aimed and not active { .none } else { .some(ink) },
                ),
            )
    }
    // Keep the last shape unpainted. It receives hover across the entire
    // handle, including the space between the rails as they separate.
    ui.Drawing(
        marks + [ui.Shape.rect(x: 0.0, y: 0.0, w: 1.0, h: 1.0, fill: .none, stroke: .none)],
        motion: .brisk,
        cursor: if side { .resize_horizontal } else { .resize_vertical },
        meaning: .picture,
        label: .some(if active { "{percent(preview)}%" } else { "Resize dock" }),
        width: .some(if side { extent } else { breadth }),
        height: .some(if side { breadth } else { extent }),
    ) {
        on hover(at): set(hovered, at)
        on drag_start(x, y): set(start, scale)
            .then(set(origin, scale - grip_position(edge, x, y)))
            .then(set(preview, scale))
        on drag_cancel: set(preview, 0.0).then(set(start, 0.0))
        on drag(x, y): set(
            preview,
            if grip_moved(start, face, origin, edge, x, y) {
                grip_size(origin, edge, x, y)
            } else { start },
        )
        on drag_end(x, y): resize_dock(s, element, origin, x, y, start: start)
            .then(set(preview, 0.0))
            .then(set(start, 0.0))
    }
}

/// Use the screen's offer, independent of the animated width of the lane.
/// Reserve the grip and the neighbours that rise on hover. Once a control
/// would fall below its regular size, the run scrolls instead.
fn fitted_scale(s: Shell, room: Float, count: Int) -> Float {
    if not s.dock_auto_fit or s.dock_fit != .floating or count == 0 {
        s.dock_scale
    } else {
        let size = dock_button_size(s, .none)
        let large = size == .large
        let face = dock_face(size)
        let gap = if s.dock_look == .tiles { 4.0 } else { 12.0 }
        let wave = if s.dock_zoom { 2.25 * s.dock_zoom_amount } else { 0.0 }
        let free = room - 60.0 - gap * count.to_float()
        let fit = free / ((count.to_float() + wave) * face)
        s.dock_scale.min(fit.max(if large { 0.85 } else { 1.0 }))
    }
}

/// Give the move handle the same resting centre as the resize handle.
/// Both follow a size preview, while only the shortcuts rise on hover.
view dock_move_handle(s: Shell, extra: Option<ExtraDock>, scale: Float) {
    let edge = extra?.edge ?? s.dock_edge
    let element = extra?.id() ?? "dock"
    let address = extra?.id() ?? s.id()
    let title = if extra != .none { edge.label() } else { std.say("Dock") }
    let extent = (dock_face(dock_button_size(s, extra)) * scale).max(36.0) * 1dp
    if edge == .left or edge == .right {
        row(min: extent, distribute: .center, fill: 0) {
            editor_handle(s, element, address, title)
        }
    } else {
        // A snug tablet shelf must give up scroll width before it
        // squeezes the grip below a touch target.
        row(min: 44dp, height: extent, align: .center, fill: 0) {
            editor_handle(s, element, address, title)
        }
    }
}

/// Resize from the edge of the shelf even when the shortcuts in the
/// middle have scrolled both ends of the list out of sight. The end
/// handles light on hover, clear of shortcuts sliding past during a resize.
template view dock_lane(
    s: Shell,
    preview: State<Float>,
    fitted: Float,
    side: Bool,
    compact: Bool,
    quiet: Bool,
    lane: View,
) {
    if compact or s.editing != "" {
        lane
    } else if side {
        // Keep the scrolling lane against the edge as its icons grow inward.
        stack(gap: .none, align: if s.dock_edge == .left { .start } else { .end }) {
            dock_grip(s, preview, fitted: fitted, cap: true, solo: quiet)
            lane
            dock_grip(s, preview, fitted: fitted, cap: true, solo: quiet)
        }
    } else {
        // Fixed shelves can be taller than the grip on touch screens,
        // especially when scrolling. Only a wave needs an anchored grip.
        row(
            gap: .none,
            align: if not s.dock_zoom {
                .center
            } else if s.dock_edge == .top { .start } else { .end },
            fill: 0,
        ) {
            dock_grip(s, preview, fitted: fitted, cap: true, solo: quiet)
            lane
            dock_grip(s, preview, fitted: fitted, cap: true, solo: quiet)
        }
    }
}

/// Keep a shortcut's resting size along the scrolling axis. A magnified
/// icon grows towards the workspace on each edge.
template view dock_groups(edge: Edge, tight: Bool, tiles: Bool, content: View) {
    // The divider has its own hit area. Match the pitch of the pins on
    // either side, including between successive unpinned apps.
    if edge == .left or edge == .right {
        stack(
            gap: if tight { .none } else if tiles { .tight } else { .sibling },
            align: if edge == .left { .start } else { .end },
        ) {
            content
        }
    } else {
        row(
            fill: 0,
            gap: if tight { .none } else if tiles { .tight } else { .sibling },
            align: if edge == .top { .start } else { .end },
        ) {
            // Keep the same row when the first running app joins the pins.
            // Changing its alignment would discard their in-flight positions.
            content
        }
    }
}

fn taskbar_status_available(s: Shell) -> Bool {
    s.dock_fit == .full
        and (s.dock_edge == .bottom or s.dock_edge == .top)
        and (not s.bar_shown or s.bar_showing != .always)
}

/// One press opens the same settings even on a device with no readings.
/// A narrow display keeps that action in the clock or profile menu.
view taskbar_status(expanded: Bool) {
    let battery = device.battery
    let visible_charge = expanded and battery.present
    let marks = if expanded {
        if let link = device.network.link { [connection_glyph(link)] } else { [] } + if device.sound.volume != .none { [volume_glyph(device.sound)] } else { [] } + if battery.present { [battery_glyph(battery)] } else { [] }
    } else { [] }
    let readings = [std.say("Quick settings")]
        + if expanded {
            if let link = device.network.link { [connection_reading(link)] } else { [] } + if let level = device.sound.volume { [volume_reading(device.sound, level)] } else { [] } + if battery.present { [battery_words(battery)] } else { [] }
        } else { [] }
    let name = readings.join(", ")
    let first = marks.first() ?? StatusGlyph.settings
    ui.Button(
        if visible_charge { "{battery.percentage}%" } else { name },
        accessible_name: name,
        description: name,
        icon: first.icon(),
        additional_icons: marks
            .filter(mark -> mark != first)
            .map(mark -> mark.icon() ?? "sliders-horizontal"),
        icon_only: not visible_charge,
        role: .bar,
    ) {
        on press: device.show_surface(device.overlays, surface: "quick-settings")
    }
}

/// Anchor utility panels at the clock that opens them. The session
/// places a panel opened beside a caret separately.
fn tray_at_foot() -> Bool {
    if bar_shows(shell) {
        shell.bar_edge == .bottom
    } else {
        shell.dock_edge == .bottom and shell.dock_fit == .full and dock_shows(shell)
    }
}

/// The dock's items in a run the person rearranges by dragging one onto another place.
/// Letting go runs `place_item`, the one action the gesture commits; a press on an item opens
/// what it stands for. A floating dock is one compact group centred on its edge; a dock that
/// rides the whole edge is the taskbar: the apps centred where there is room, then the time and the
/// device's status trailing, in the one bar the theme draws as a bar's. A dock at a
/// leading or trailing edge runs top to bottom. A dock along the top or the foot holding more
/// than its edge has room for scrolls along it, so the dock stays on the output.
///
/// The run holds the items the shell's document keeps, which a drag rearranges. The apps running
/// now follow it, along the same edge and in the same direction (`dock_running_tiles`): a running
/// app the person never pinned names no document, so a drop could carry nothing of it — it is
/// drawn, and pressed, and not dragged. They stand the run's own gap apart, so a badge on a
/// tile's corner never reaches the next.
view dock_run(s: Shell, compact_width: Float, span: Float) {
    state preview: Float = 0.0
    let access = s.dock_edge == .left or s.dock_edge == .right
    let across = s.dock_fit == .full
    let front = dock_focus(s)
    // On compact screens the trailing end can be outside the scroll viewport.
    // Put restore targets within reach even when every window is minimized.
    let minimized = if s.editing == "" and shown_style() == "so.tilo.shell:desktop" {
        minimized_here(layout)
    } else { [] }
    let saved = saved_shortcuts(s, .none)
    // A centred taskbar shifts by more than half a button when a preview
    // is appended. Land a lone window in its own slot so the next press
    // restores it. Leave separate targets for groups and hidden shortcuts.
    let running = if s.dock_running {
        running_beside(s, if compact_width > 0.0 { minimized } else { [] })
    } else { [] }
    let landings = if s.preset == .windows
        and across
        and not access
        and compact_width == 0.0
        and s.dock_look == .tiles
        and not minimized.is_empty() {
        let keys = saved.filter(i -> i.pinned or s.dock_running).map(i -> i.key)
            + running.map(i -> i.key)
        minimized
            .filter(
                p -> if let w = shown_window(p) {
                    not w.elsewhere
                        and keys.contains(w.app_key)
                        and not device.windows.all.any(
                            other -> not other.elsewhere
                                and other.app_key == w.app_key
                                and other.key != w.key,
                        )
                } else { false },
            )
            .map(p -> p.key)
    } else { [] }
    let held = minimized.filter(p -> not landings.contains(p.key))
    // An app selected from the desktop can be beyond the visible pins.
    // On a phone, keep the restore group reachable while windows are down.
    let reveal = if s.editing != "" {
        shortcut_reveal(s, .none)
    } else if compact_width > 0.0 and not held.is_empty() { "restore" } else { front }
    let loose = running.len() + held.len()
    let count = saved.filter(i -> i.pinned or s.dock_running).len() + loose
    // The launcher and the first running apps share a single shelf until
    // there are actual pinned shortcuts or minimized previews to separate.
    let launcher_only = count == loose + 1
        and saved.any(i -> i.key == "launcher" and (i.pinned or s.dock_running))
    let pins_split = count > loose
        and loose > 0
        and (across or not launcher_only or running.is_empty())
    let windows_split = not running.is_empty() and not held.is_empty()
    let quiet = pins_split or windows_split or count == 1 and not across
    // Each divider adds its own width and one gap. The floating shelf
    // already reserves one in fitted_scale. Compact runs omit both.
    let grip_span = if s.dock_look == .tiles { 20.0 } else { 28.0 }
    let extra_grip = if pins_split and windows_split and compact_width == 0.0 {
        grip_span
    } else { 0.0 }
    let fitted = fitted_scale(s, span - extra_grip, count)
    let preferred = if preview > 0.0 { preview } else { fitted }
    // The items keep the dock's floor as one grows: a magnified tile makes the run taller, and a
    // run centred in it would lift every other tile off the floor and push a badge past the
    // body's edge. They sit on the edge the dock stands on, so a tile grows into the page, as
    // the dock's setting says, and never takes its neighbours with it.
    if across and not access {
        // Keep the tray clear even at the largest scale. A long run takes
        // the whole scrolling lane, including the unused leading space.
        let tiles = count
        // A taskbar can be the only system bar on the display. Leave the
        // live controls outside the scrollable run even on a full shelf.
        let tray = not bar_shows(s)
        let sharing = tray
            and (not device.shares.sharing.is_empty() or not device.shares.starting.is_empty())
        let recording = tray and not device.sound.uses.is_empty()
        let reserve = 144.0 + if sharing { 48.0 } else { 0.0 } + if recording { 48.0 } else { 0.0 }
        // A small tablet can fit the pinned apps before it can fit a
        // separate clock, bell and person. Use the saved scale again
        // when there is room.
        let pack = compact_width == 0.0
            and s.editing == ""
            and span > 0.0
            and span < 42.0 * space.rem
            and span < 16.0 * space.rem + tiles.to_float() * 54.0 * s.dock_scale
        let fitting_width = if pack { span } else { compact_width }
        let fitting = fitting_width > 0.0
        let tight = fitting and fitting_width < reserve + 48.0 * tiles.to_float()
        // Keep the launcher within thumb reach while the active window
        // scrolls into view. Respect a custom order, and put it back in
        // the drag run for editing or a continuous magnification wave.
        let anchor = if tight and s.editing == "" and not s.dock_zoom {
            if let first = saved.first() {
                if first.key == "launcher" and (first.pinned or s.dock_running) { first }
            }
        }
        let shown = if preview > 0.0 {
            preview
        } else if fitting {
            s.dock_scale.min(
                ((fitting_width - reserve) / tiles.max(1).to_float() - 4.0).max(48.0) / 48.0,
            )
        } else { s.dock_scale }
        // Balance the two sides of the taskbar until the tray needs its
        // own space. The empty side then gives way before the apps scroll.
        let centered = s.preset == .windows and not tight
        // Time, notifications and profile need three touch targets
        // plus the clock label and gaps, even with a precise pointer attached.
        // The clock grows with text size even when the touch targets stay fixed.
        let tray_room = reserve + (5.0 * space.rem).max(72.0) - if s.preset == .windows and tray { 48.0 } else { 0.0 }
        // Count both halves of the tray for a centred run. Budget the
        // largest status group even when a device disconnects, so pins
        // stay still as readings arrive. Never remove a grip mid-drag.
        let divider = not fitting and pins_split
        let restore_divider = not fitting and windows_split
        let grips = if divider { grip_span } else { 0.0 } + if restore_divider { grip_span } else { 0.0 }
        let lane = tiles.to_float() * (54.0 * s.dock_scale).max(52.0) + grips
        let spare = (span - lane) / if centered { 2.0 } else { 1.0 } - tray_room
        let readings = 80.0 + 3.0 * space.rem
        let expanded = spare >= readings
        let controls = tray and s.dock_status and not fitting and spare >= 48.0
        row(fill, gap: if fitting or centered { .none } else { .sibling }, align: .center) {
            // Balance the move and resize controls against the tray. Opening
            // the inspector must not move a centred app under the pointer.
            if s.editing != "" and compact_width == 0.0 {
                row(gap: .tight, align: .center, fill: if centered { 1 } else { 0 }) {
                    editor_handle(s, "dock", s.id(), "Dock")
                    dock_grip(s, preview)
                }
            } else if centered {
                spacer()
            } else if not fitting {
                stack(min: 6dp) {
                }
            }
            // The editor grip fits the resting face. Reserve extra height
            // only when the icons can grow beyond their inset.
            let clearance = if s.dock_zoom { 16.0 } else { 2.0 }
            let extent = if space.compact {
                1dp * (clearance + 48.0 * shown.max(1.0))
            } else if dock_button_size(s, .none) == .large {
                1dp * (clearance + 40.0 * shown)
            } else {
                1dp * (16.0 + 32.0 * shown).max(48.0 * shown + 2.0)
            }
            if let start = anchor {
                dock_tile(s, start, front, preview: shown)
            }
            ui.Scroll(
                strip: true,
                keep: reveal,
                across: true,
                centre: true,
                fill: if centered { 0 } else { 1 },
                height: extent,
            ) {
                row(
                    gap: if fitting {
                        .none
                    } else if s.dock_look == .tiles { .tight } else { .sibling },
                    align: .center,
                    height: extent,
                ) {
                    if compact_width > 0.0 and not held.is_empty() {
                        minimized_windows(held, shown)
                    }
                    ui.DragRun(
                        fill: 0,
                        axis: .horizontal,
                        align: .center,
                        gap: if fitting {
                            .none
                        } else if s.dock_look == .tiles { .tight } else { .sibling },
                    ) {
                        on drop(moved: DockItem, at: Int): place_item(
                            s,
                            moved,
                            at,
                            after_launcher: anchor != .none,
                        )
                        for item in saved {
                            if (anchor == .none or item.key != "launcher")
                                and (item.pinned or s.dock_running) {
                                ui.DragItem(item, title: dock_item_name(item)) {
                                    on activate: if s.editing != "" {
                                        edit_desktop(s, "dock", shortcut: item.key)
                                    } else if item.key == "launcher" {
                                        device.show_surface(device.overlays, surface: "launcher")
                                    } else { open_item(s, item.key) }
                                    dock_tile(s, item, front, preview: shown, landings: landings)
                                }
                            }
                        }
                    }
                    if divider {
                        if s.editing == "" {
                            dock_grip(s, preview)
                        } else {
                            // The editor moves the grip beside the handle. Keep
                            // its slot so neither group shifts on entry.
                            stack(min: 16dp) {
                            }
                        }
                    }
                    dock_running_tiles(s, running, front, preview: shown, landings: landings)
                    if compact_width == 0.0 and not held.is_empty() {
                        if restore_divider {
                            dock_grip(s, preview)
                        }
                        minimized_windows(held, shown)
                    }
                }
            }
            row(
                gap: if pack { .none } else if space.compact { .related } else { .tight },
                align: .center,
                distribute: .end,
                fill: if centered { 1 } else { 0 },
            ) {
                if not space.compact and (s.preset != .windows or not tray) {
                    ui.Button("Edit desktop", icon: .pencil, icon_only: true, role: .plain) {
                        on press: edit_desktop(s, "dock")
                    }
                }
                if sharing {
                    continuity_offer(false, true)
                }
                if recording {
                    capture_status(true)
                }
                if controls {
                    taskbar_status(expanded)
                }
                clock_or_news(fitting, bar_is_narrow(space.width), true, tight_tray: tight or pack)
            }
        }
    } else {
        // A phone still gives every icon its full touch target. Spend spare
        // width on the preferred size before letting a long dock scroll.
        let joined = join_side_docks(s, compact_width)
        let fitting = compact_width > 0.0
        let shown = if fitting and access {
            s.dock_scale.min(side_face(s, compact_width) / 48.0)
        } else if joined {
            s.dock_scale.min(1.0)
        } else if fitting {
            compact_shelf_scale(compact_width, count, s.dock_scale)
        } else { preferred }
        let tight = joined
            or fitting and not access and compact_shelf_tight(compact_width, count, shown)
        if s.editing != "" and not fitting {
            dock_move_handle(s, .none, shown)
        }
        dock_lane(s, preview, fitted, access, fitting, quiet) {
            ui.Scroll(strip: true, across: not access, keep: reveal) {
                dock_groups(s.dock_edge, tight, s.dock_look == .tiles) {
                    if compact_width > 0.0 and not held.is_empty() {
                        minimized_windows(held, shown)
                    }
                    ui.DragRun(
                        fill: 0,
                        gap: if tight {
                            .none
                        } else if s.dock_look == .tiles { .tight } else { .sibling },
                        axis: if access { .vertical } else { .horizontal },
                        distribute: .center,
                        align: if s.dock_edge == .top or s.dock_edge == .left {
                            .start
                        } else { .end },
                    ) {
                        on drop(moved: DockItem, at: Int): place_item(s, moved, at)
                        for item in saved {
                            if item.pinned or s.dock_running {
                                ui.DragItem(item, title: dock_item_name(item)) {
                                    on activate: if s.editing != "" {
                                        edit_desktop(s, "dock", shortcut: item.key)
                                    } else if item.key == "launcher" {
                                        device.show_surface(device.overlays, surface: "launcher")
                                    } else { open_item(s, item.key) }
                                    dock_tile(s, item, front, preview: shown)
                                }
                            }
                        }
                    }
                    if not fitting and s.editing == "" and pins_split {
                        dock_grip(s, preview, fitted: fitted)
                    }
                    if not running.is_empty() {
                        dock_running_tiles(s, running, front, preview: shown, landings: [])
                    }
                    if compact_width == 0.0 and not held.is_empty() {
                        if not fitting and windows_split {
                            dock_grip(s, preview, fitted: fitted)
                        }
                        minimized_windows(held, shown)
                    }
                    if joined {
                        for edge in [Edge.left, Edge.right] {
                            if let d = s.docks.find(d -> d.edge == edge) {
                                stack(min: 8dp) {
                                }
                                extra_run(s, d, compact_width, true)
                            }
                        }
                    }
                }
            }
        }
    }
    // Keep the resize handle beside the scrolling run, so a long row
    // of shortcuts cannot push it out of reach. The full taskbar has
    // its own pair of controls beside the app group.
    if s.editing != "" and compact_width == 0.0 and (access or not across) {
        dock_grip(s, preview, fitted: fitted)
    }
}

/// The apps running on this device that the dock's document does not keep, one item an app: the
/// window of it the person was in last, named and drawn as that window is. A window of another
/// of the person's devices is not a window of this shell's dock, and an app the document already
/// holds (pinned, or pinned and running) stands in the run, once.
fn unfiled_running(s: Shell) -> List<DockItem> {
    running_beside(s, [])
}

fn running_beside(s: Shell, previews: List<LayoutPlace>) -> List<DockItem> {
    // Moving a shortcut moves its running indicator too. Only synthesize
    // a tile for an app without a shortcut on any dock.
    let pinned = s.dock_items.map(item -> item.key)
        + s.docks.flat_map(d -> d.items.map(item -> item.key))
    // Sort stably by app so its most recent window leads its run.
    // Compare neighbours once instead of searching from the start for every tab.
    let by_app = device.windows.all
        .filter(w -> not w.elsewhere and not previews.any(p -> p.key == w.key))
        .sort_by(w -> w.recency)
        .sort_by(w -> w.app_key)
    by_app.flat_map(
        (w, i) -> if (i == 0 or by_app.at(i - 1)?.app_key != .some(w.app_key))
            and not pinned.contains(w.app_key) {
            [running_item(w)]
        } else { [] },
    )
}

/// The dock's item for the running window `w`: the window's app, by its `app_key`, named as the
/// window names it, with the window's own glyph.
fn running_item(w: device.Window) -> DockItem {
    return DockItem(
        key: w.app_key,
        title: w.origin_app,
        icon: w.icon,
        pinned: false,
        running: true,
        badge: 0,
        attention: false,
    )
}

/// The running apps the document does not keep, each a tile of its own after the run and along
/// its edge: a press opens or focuses its window, and it keeps its badge. It is not a
/// `ui.DragItem`, which names the document an item stands for: a running app the person never
/// pinned has one only here, not in the shell's document. Pinning the app puts it in the run,
/// where it is rearranged.
view dock_running_tiles(
    s: Shell,
    running: List<DockItem>,
    front: Text,
    preview: Float,
    landings: List<Text>,
) {
    // Share the parent lane with the pins. A nested row claims the full
    // available width and compresses the pinned icons into half their run.
    for item in running.keyed_by(.key) {
        dock_tile(s, item, front, preview: preview, landings: landings)
    }
}

/// One local app's tabs, in the same order as the window switcher.
fn dock_windows(key: Text) -> List<device.Window> {
    device.windows.all.filter(w -> w.app_key == key and not w.elsewhere).sort_by(w -> w.recency)
}

/// Use a window's stable group for cycling. Older readings omit the
/// group for standalone windows, which still have a unique tab key.
fn dock_group(w: device.Window) -> Text {
    if w.group_key == "" { w.key } else { w.group_key }
}

/// Count only the windows a second press can visit. The mark has room for
/// three segments. Stop there, even when an app has hundreds of tabs.
fn dock_peers(windows: List<device.Window>, destination: Option<device.Window>) -> Int {
    if windows.len() < 2 {
        return 0
    }
    if let first = destination {
        let group = dock_group(first)
        if let second = windows.find(
                w -> w.workspace_key == first.workspace_key and dock_group(w) != group,
            ) {
            let other = dock_group(second)
            if windows.len() > 2
                and windows.any(
                    w -> w.workspace_key == first.workspace_key
                        and dock_group(w) != group
                        and dock_group(w) != other,
                ) {
                return 2
            }
            return 1
        }
    }
    0
}

/// Use the current workspace first. An app open only in another workspace
/// still has a destination, but repeated presses stay in the chosen workspace.
fn dock_destination_window(windows: List<device.Window>, front: Text) -> Option<device.Window> {
    if windows.len() < 2 {
        return windows.first()
    }
    if let current = windows.find(w -> w.key == front) {
        let group = dock_group(current)
        let peers = windows.filter(
            w -> w.workspace_key == current.workspace_key and dock_group(w) != group,
        )
        if peers.is_empty() {
            return .some(current)
        }
        // Focus changes recency. Walking stable groups prevents a three-window
        // app from bouncing between just the last two windows.
        let ordered = peers.sort_by(w -> w.tab_index).sort_by(w -> dock_group(w))
        return ordered.find(w -> dock_group(w) > group) ?? ordered.first()
    }
    let workspace = front_workspace()
    windows.find(w -> w.workspace_key == workspace) ?? windows.first()
}

/// Only a single, visible desktop window toggles. Keep cycling groups
/// and leave the active tab alone when its neighbours share one frame.
fn taskbar_toggle(s: Shell, windows: List<device.Window>, front: Text) -> Bool {
    s.preset == .windows
        and s.editing == ""
        and front != ""
        and windows.len() == 1
        and windows.first()?.key == .some(front)
        and shown_style() == "so.tilo.shell:desktop"
        and front_place(layout) == front
}

/// Resolve again at activation so a window closed since paint cannot be chosen.
action open_item(s: Shell, key: Text (label: "App")) {
    let windows = dock_windows(key)
    let front = dock_focus(s)
    if taskbar_toggle(s, windows, front) {
        minimize_window(s, front)
    } else if let w = dock_destination_window(windows, front) {
        if let held = s.minimized.find(m -> m.place == w.key) { s.minimized.remove(held) }
        session.focus(window: window(w))
    } else { session.open_app(app: key) }
}

// A deleted shortcut can lose its fields before it leaves the collection.
// Only addressable entries have a button, a position and a drag target.
fn saved_shortcuts(s: Shell, extra: Option<ExtraDock>) -> List<DockItem> {
    if let d = extra {
        d.items.filter(i -> i.key.trim() != "")
    } else {
        s.dock_items.filter(i -> i.key.trim() != "")
    }
}

/// A move in the inspector can put the same shortcut outside the strip.
/// Include its position so only selection and position changes request
/// another reveal. Scrolling by hand stays put between edits.
fn shortcut_reveal(s: Shell, extra: Option<ExtraDock>) -> Text {
    let key = s.editing_shortcut
    if key == "" or s.editing != (extra?.id() ?? "dock") {
        return ""
    }
    let at = saved_shortcuts(s, extra).map(i -> i.key).index_of(key) ?? -1
    "{key}/{at}"
}

/// What the dock names an item: the app's or the resource's own name, and the launcher's this
/// package's, in the person's language.
fn dock_item_name(item: DockItem) -> Text {
    if item.key == "launcher" { std.say("Launcher") } else { item.title }
}

/// A minimize or restore updates the desktop before the next window reading.
/// Resolve the front place once for the run, including additional docks.
fn dock_focus(s: Shell) -> Text {
    let windows = device.windows.all
    if shown_style() == "so.tilo.shell:desktop" {
        let front = front_place(layout)
        if front != "" and windows.any(w -> w.key == front and not w.elsewhere) {
            return front
        }
    }
    windows
        .find(
            w -> w.focused and not w.elsewhere and not s.minimized.any(m -> m.place == w.key),
        )
        ?.key
        ?? ""
}

/// One segment in the fixed 16 by 6 point running mark, rotated on side docks.
fn dock_mark(side: Bool, offset: Float, span: Float, depth: Float, focused: Bool) -> ui.Shape {
    let cross = (6.0 - depth) / 12.0
    ui.Shape.rect(
        x: if side { cross } else { offset / 16.0 },
        y: if side { offset / 16.0 } else { cross },
        w: if side { depth / 6.0 } else { span / 16.0 },
        h: if side { span / 16.0 } else { depth / 6.0 },
        round: 0.5,
        fill: .some(if focused { .accent } else { .muted }),
    )
}

/// The button and the edge preview respect the same per-shortcut badge settings.
fn dock_attention(item: DockItem, windows: List<device.Window>, style: DockBadge) -> Bool {
    style != .off and (item.attention or windows.any(w -> w.attention))
}

fn dock_count(item: DockItem) -> Int {
    if item.badge_style == .number { item.badge } else { 0 }
}

fn dock_unread(item: DockItem) -> Bool {
    item.badge_style == .dot and item.badge > 0
}

/// One dock item: its glyph, with its badge on the glyph's top trailing corner (the count of what
/// is new, or the mark that it wants the person), as a dock has always badged an app. The count is
/// the button's own (`count:`), so it stands on the glyph and never on the tile beside it, and the
/// name read out says it.
///
/// Magnified, the tile under the pointer grows and the run gives it the room, as a dock's icons
/// do: the growth is the toolkit's (`ui.Magnify`), where the pointer is known between frames, so
/// a neighbouring item makes room in the same frame rather than a rebuild later.
view dock_tile(
    s: Shell,
    item: DockItem,
    front: Text,
    preview: Float,
    extra: Option<ExtraDock> = .none,
    folded: Bool = false,
    landings: List<Text> = [],
) {
    let title = dock_item_name(item)
    let windows = dock_windows(item.key)
    let current = windows.find(w -> w.key == front)
    let destination = dock_destination_window(windows, front)
    let landing = if let w = destination { if landings.contains(w.key) { w.key } }
    let window_title = if (destination?.title ?? "") != "" {
        destination?.title ?? title
    } else { title }
    let peers = if s.editing == "" { dock_peers(windows, destination) } else { 0 }
    let is_running = landing == .none and (item.running or not windows.is_empty())
    let attention = dock_attention(item, windows, item.badge_style)
    let count = dock_count(item)
    let unread = dock_unread(item)
    let focused = if s.editing != "" {
        s.editing == (extra?.id() ?? "dock") and s.editing_shortcut == item.key
    } else { front != "" and current != .none }
    let name = if attention {
        if count > 0 {
            "{title}, {item.badge} new, needs attention"
        } else { "{title} needs attention" }
    } else if unread {
        "{title}, new activity"
    } else if count == 0 { title } else { "{title}, {item.badge} new" }
    let edge = if folded { Edge.bottom } else { extra?.edge ?? s.dock_edge }
    let access = edge == .left or edge == .right
    let look = extra?.look ?? s.dock_look
    let size = dock_button_size(s, extra)
    let scale = if preview > 0.0 { preview } else { extra?.scale ?? s.dock_scale }
    let element = if let d = extra { d.id() } else { "dock" }
    let zoom = extra?.zoom ?? if s.dock_zoom { s.dock_zoom_amount } else { 0.0 }
    layers(fill: 0) {
        ui.ContextMenu {
            if item.key != "launcher" {
                ui.MenuItem("New window", icon: .plus) {
                    on choose: session.open_app(app: item.key)
                }
                if let d = extra {
                    ui.MenuItem("Remove shortcut", icon: .x) {
                        on choose: remove_shortcut(d, item)
                    }
                } else if let held = s.dock_items.find(i -> i.key == item.key) {
                    ui.MenuItem("Remove from the dock", icon: .pin) {
                        on choose: unpin(s, held)
                    }
                } else {
                    ui.MenuItem("Pin to the dock", icon: .pin) {
                        on choose: pin(s, key: item.key, title: item.title, icon: item.icon)
                    }
                }
                if windows.len() > 1 {
                    ui.MenuSeparator()
                    for w in windows {
                        ui.MenuItem(w.title, checked: w.key == front) {
                            on choose: restore_window(s, w.key)
                        }
                    }
                }
                if let w = current ?? destination {
                    ui.MenuSeparator()
                    ui.MenuItem("Close", icon: .x) {
                        on choose: session.close(place: the_place(w.key))
                    }
                }
            }
            if item.key != "launcher" {
                ui.MenuSeparator()
            }
            ui.MenuItem("Edit desktop", icon: .pencil) {
                on choose: edit_desktop(s, element, shortcut: item.key)
            }
            ui.MenuItem("Style settings", icon: .settings) {
                on choose: open_style_settings(s)
            }
        }
        ui.Magnify(
            active: focused and look == .tiles,
            destination: landing,
            preview: if destination?.preview == .some("live") { landing },
            keep: if focused {
                if s.editing == "" { front } else { shortcut_reveal(s, extra) }
            },
            scale: scale,
            tile: if look == .tiles {
                if item.icon == "" { item.key } else { item.icon }
            },
            zoom: zoom,
            axis: if access { .vertical } else { .horizontal },
        ) {
            ui.Button(
                name,
                icon: item.icon,
                icon_only: true,
                clock_minute: dock_clock_minute(look, item.key, item.icon),
                calendar_day: dock_calendar_day(look, item.key, item.icon),
                role: if look == .tiles { .tile } else { .plain },
                toggled: focused and look != .tiles,
                description: if taskbar_toggle(s, windows, front) {
                    "Minimize {window_title}"
                } else if s.editing == ""
                    and s.preset == .windows
                    and windows.len() == 1
                    and s.minimized.any(m -> destination?.key == .some(m.place)) {
                    "Restore {window_title}"
                } else if s.editing == ""
                    and (not focused or peers > 0)
                    and (destination?.title ?? "") != ""
                    and destination?.title != .some(title) {
                    "Switch to {destination?.title ?? title}"
                } else { name },
                size: if size == .small {
                    .small
                } else if size == .large { .large } else { .regular },
                count: count,
                dot: attention or unread,
                alert: attention,
            ) {
                on press: if s.editing != "" {
                    edit_desktop(s, element, shortcut: item.key)
                } else if item.key == "launcher" {
                    device.show_surface(device.overlays, surface: "launcher")
                } else { open_item(s, item.key) }
            }
        }
        if item.key != "launcher" or s.editing != "" {
            // Keep a pinned app's mark mounted. Launch and quit grow or
            // contract it around its centre without changing the hit box.
            let taskbar = s.preset == .windows and look == .tiles
            let span = if focused and s.editing != "" {
                12.0
            } else if not is_running {
                0.0
            } else if peers > 0 {
                if focused and peers == 1 { 10.0 } else if focused or taskbar { 6.0 } else { 4.0 }
            } else if taskbar {
                if focused { 16.0 } else { 8.0 }
            } else if focused { 10.0 } else { 4.0 }
            let depth = if focused and s.editing != "" {
                3.0
            } else if not is_running { 0.0 } else if taskbar or focused { 3.0 } else { 4.0 }
            // Retain all three segments so a new window grows its own dot
            // while the existing ones slide apart. The whole run stays centred.
            let step = depth + 2.0
            let start = (16.0 - span - step * peers.to_float()) / 2.0
            let next = start + span + if peers > 0 { 2.0 } else { 0.0 }
            let last = next + if peers > 1 { step } else if peers > 0 { depth } else { 0.0 }
            row(
                at: if edge == .left {
                    .leading
                } else if edge == .right {
                    .trailing
                } else if edge == .top { .top } else { .bottom },
                distribute: .center,
                align: .center,
            ) {
                ui.Drawing(
                    [
                        dock_mark(access, start, span, depth, focused),
                        dock_mark(
                            access,
                            next,
                            if peers > 0 { depth } else { 0.0 },
                            depth,
                            focused,
                        ),
                        dock_mark(
                            access,
                            last,
                            if peers > 1 { depth } else { 0.0 },
                            depth,
                            focused,
                        ),
                    ],
                    motion: .brisk,
                    meaning: .decoration,
                    width: .some(if access { 6.0 } else { 16.0 }),
                    height: .some(if access { 16.0 } else { 6.0 }),
                )
            }
        }
    }
}

template view shortcut_lane(joined: Bool, side: Bool, keep: Text, content: View) {
    if joined {
        content
    } else {
        ui.Scroll(strip: true, across: not side, keep: keep) {
            content
        }
    }
}

view extra_run(s: Shell, d: ExtraDock, compact_width: Float, folded: Bool) {
    let joined = folded and join_side_docks(s, compact_width)
    let saved = saved_shortcuts(s, .some(d))
    let compact = compact_width > 0.0
    state preview: Float = 0.0
    let side = not folded and (d.edge == .left or d.edge == .right)
    let shown = if not compact {
        preview
    } else if joined {
        d.scale.min(1.0)
    } else if side {
        d.scale.min(side_face(s, compact_width) / 48.0)
    } else {
        compact_shelf_scale(compact_width, saved.len(), d.scale)
    }
    let front = dock_focus(s)
    let caps = not compact and s.editing == "" and not saved.is_empty()
    let solo = saved.len() == 1
    if caps {
        dock_grip(s, preview, d, cap: true, solo: solo)
    } else if s.editing != "" and not compact {
        dock_move_handle(s, .some(d), if preview > 0.0 { preview } else { d.scale })
    }
    if saved.is_empty() {
        ui.Button("Add shortcut", icon: .plus, icon_only: true) {
            on press: choose_shortcuts(s, d.id())
        }
    } else {
        let reveal = if s.editing == "" { front } else { shortcut_reveal(s, .some(d)) }
        shortcut_lane(joined, side, reveal) {
            ui.DragRun(
                fill: 0,
                gap: if joined
                    or compact
                        and not side
                        and compact_shelf_tight(compact_width, saved.len(), shown) {
                    .none
                } else if d.look == .tiles { .tight } else { .sibling },
                axis: if side { .vertical } else { .horizontal },
                distribute: .center,
                align: if d.edge == .left or d.edge == .top { .start } else { .end },
            ) {
                on drop(moved: DockItem, at: Int): arrange_shortcut(d, moved, at)
                for item in saved {
                    ui.DragItem(item, title: dock_item_name(item)) {
                        on activate: if s.editing != "" {
                            edit_desktop(s, d.id(), shortcut: item.key)
                        } else if item.key == "launcher" {
                            device.show_surface(device.overlays, surface: "launcher")
                        } else { open_item(s, item.key) }
                        dock_tile(s, item, front, shown, extra: d, folded: folded)
                    }
                }
            }
        }
    }
    if caps or s.editing != "" and not compact {
        dock_grip(s, preview, d, cap: caps, solo: solo)
    }
}

view extra_dock(s: Shell, d: ExtraDock, compact_width: Float, folded: Bool) {
    if not folded and (d.edge == .left or d.edge == .right) {
        row(fill: 0, align: .center, padding: if compact_width > 0.0 { .tight } else { .related }) {
            ui.Chrome(
                name: "Dock",
                selected: s.editing == d.id(),
                shape: .rounded,
                edge: if d.edge == .left { .leading } else { .trailing },
                material: if d.finish == .translucent { .glass } else { .calm },
                reserve: true,
            ) {
                stack(align: if d.edge == .left { .start } else { .end }) {
                    extra_run(s, d, compact_width, folded)
                }
            }
        }
    } else {
        row(distribute: .center, align: .center, padding: if folded { .tight } else { .related }) {
            ui.Chrome(
                name: "Dock",
                selected: s.editing == d.id(),
                shape: .rounded,
                edge: if d.edge == .top { .top } else { .bottom },
                material: if d.finish == .translucent { .glass } else { .calm },
                reserve: true,
            ) {
                row(align: if d.edge == .top { .start } else { .end }) {
                    extra_run(s, d, compact_width, folded)
                }
            }
        }
    }
}

fn fold_side_docks(s: Shell, width: Float) -> Bool {
    width > 0.0
        and width < 440.0
        and side_reserved(s, .left, true)
        and side_reserved(s, .right, true)
}

/// Share the floating shelf to leave room for the document. The editor
/// keeps separate grounds so each dock can still be selected.
fn join_side_docks(s: Shell, width: Float) -> Bool {
    width > 0.0
        and dock_shows(s)
        and not frames_style()
        and s.dock_edge == .bottom
        and s.dock_fit == .floating
        and s.editing == ""
        and fold_side_docks(s, width)
}

// Only the system apps own the live faces. Other apps may use the same glyphs.
fn dock_clock_minute(look: DockLook, key: Text, icon: Text) -> Option<Int> {
    if look == .tiles and key == "so.tilo.clocks" and icon == "clock" {
        device.time.minute_of_day
    } else { .none }
}

fn dock_calendar_day(look: DockLook, key: Text, icon: Text) -> Int {
    if look == .tiles and key == "so.tilo.calendar" and icon == "calendar" {
        device.time.day
    } else { 0 }
}
