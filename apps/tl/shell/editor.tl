/// Each additional dock owns its order, size, magnification and material.
type ExtraDock {
    edge: Edge = .left
    items: Collection<DockItem>
    size: Size = .large
    scale: Float = 1.2
    look: DockLook = .tiles
    zoom: Float = 0.4
    finish: Finish = .translucent
}

action edit_desktop(s: Shell, element: Text, shortcut: Text = "") (label: "Edit desktop") {
    s.settings_open = false
    s.editing = element
    s.editing_shortcut = shortcut
    s.choosing_shortcuts = false
}

action choose_shortcuts(s: Shell, element: Text) (label: "Add shortcut") {
    require element == "dock" or s.docks.any(d -> d.id() == element) "Choose a dock"
    edit_desktop(s, element)
    s.choosing_shortcuts = true
}

action finish_editing(s: Shell) (label: "Done") {
    s.editing = ""
    s.editing_shortcut = ""
    s.choosing_shortcuts = false
}

action add_dock(s: Shell, edge: Edge) (label: "Add dock") {
    require edge != s.dock_edge and not s.docks.any(d -> d.edge == edge) "This edge already has a dock"
    let made = s.docks.insert(ExtraDock(edge: edge, size: s.dock_size))
    made.items.insert(DockItem(key: "launcher", icon: "layout-grid"))
    edit_desktop(s, made.id())
}

action remove_dock(s: Shell, d: ExtraDock) (label: "Remove dock") {
    s.docks.remove(d)
    edit_desktop(s, "dock")
}

action add_shortcut(d: ExtraDock, key: Text, title: Text, icon: Text) (label: "Add shortcut") {
    require not d.items.any(i -> i.key == key) "{title} is on the dock already"
    d.items.insert(DockItem(key: key, title: title, icon: icon))
}

action remove_shortcut(d: ExtraDock, item: DockItem) (label: "Remove shortcut") {
    d.items.remove(item)
}

action arrange_shortcut(d: ExtraDock, item: DockItem, at: Int) (label: "Move shortcut") {
    if d.items.any(i -> i == item) { d.items.move(item, to: at) }
}

action size_shortcuts(d: ExtraDock, size: Size) (label: "Dock size: {size}", group: "Dock") {
    d.size = size
}

action finish_dock(d: ExtraDock, finish: Finish) (label: "Dock material") {
    d.finish = finish
}

/// Drop and keyboard selection share the same move. An occupied edge swaps docks.
action move_chrome(s: Shell, element: Text, edge: Edge) (label: "Move to edge") {
    if element == "bar" {
        if edge == .top or edge == .bottom { bar_on(s, edge) }
    } else if element == "dock" {
        dock_on(s, edge)
    } else if let d = s.docks.find(item -> item.id() == element) {
        let was = d.edge
        if edge == s.dock_edge {
            s.dock_edge = was
        } else if let other = s.docks.find(item -> item.edge == edge) {
            other.edge = was
        }
        d.edge = edge
    }
}

action dock_drop(s: Shell, held: host.Resource, edge: Edge) (label: "Move to edge") {
    // Moving the selected dock keeps its shortcut inspector open.
    let shortcut = s.editing_shortcut
    if held.id() == s.id() {
        move_chrome(s, "dock", edge)
        edit_desktop(s, "dock", if s.editing == "dock" { shortcut } else { "" })
    } else if held.id() == viewing.id() {
        move_chrome(s, "bar", edge)
        edit_desktop(s, "bar")
    } else if s.docks.any(d -> d.id() == held.id()) {
        move_chrome(s, held.id(), edge)
        edit_desktop(s, held.id(), if s.editing == held.id() { shortcut } else { "" })
    }
}

/// Press a handle to select the element or drag it directly to another edge.
view editor_handle(s: Shell, element: Text, address: Text, title: Text) {
    let extra = s.docks.find(d -> d.id() == element)
    let look = extra?.look ?? s.dock_look
    let scale = extra?.scale ?? s.dock_scale
    let face = dock_face(dock_button_size(s, extra))
    let items = if element == "dock" {
        saved_shortcuts(s, .none).filter(item -> item.pinned or s.dock_running)
            + if s.dock_running { unfiled_running(s) } else { [] }
    } else if extra != .none { saved_shortcuts(s, extra) } else { [] }
    ui.DragSource(
        address,
        title: title,
        handle: true,
        preview_tiles: items.map(item -> if item.icon == "" { item.key } else { item.icon }),
        preview_plain: look != .tiles,
        preview_size: face * scale,
        preview_min_size: face
            * if element == "dock" { fitted_scale(s, 0.0, items.len()) } else { scale },
    ) {
        on activate: edit_desktop(s, element)
        marks: {
            // Only the first screenful can have artwork on a landing guide.
            for item in items.take(128) {
                let windows = dock_windows(item.key)
                let attention = dock_attention(item, windows, item.badge_style)
                ui.DragMark(
                    count: dock_count(item),
                    dot: attention or dock_unread(item),
                    alert: attention,
                    running: item.running or not windows.is_empty(),
                    selected: s.editing == element and s.editing_shortcut == item.key,
                )
            }
        }
        if space.compact {
            row(min: 44dp, padding: .sibling, align: .center, distribute: .center) {
                ui.Icon(
                    .grip_vertical,
                    accent: s.editing == element,
                    secondary: s.editing != element,
                )
            }
        } else {
            row(gap: .tight, align: .center, padding: .related) {
                ui.Icon(
                    .grip_vertical,
                    accent: s.editing == element,
                    secondary: s.editing != element,
                )
                ui.Text(title, role: .label, secondary: s.editing != element)
            }
        }
    }
}

/// Depth of each drop target, also kept clear beside the inspector.
fn edge_lane() -> Float {
    84.0
}

view edge_target(s: Shell, edge: Edge, span: Float) {
    // A handle can be picked up without selecting it in the inspector first.
    // Guide the actual resource being carried, including swaps between docks.
    let side = edge == .left or edge == .right
    // Side docks sit between the system bar and the opposite edge.
    // Keep status controls visible while dragging all the way to a corner.
    let bar_space = if side and bar_shows(s) { (3.0 * space.rem).max(52.0) } else { 0.0 }
    let main = if edge != s.dock_edge { [s.id()] } else { [] }
    let bar = if not side and edge != s.bar_edge { [viewing.id()] } else { [] }
    let sources = main + bar + s.docks.filter(d -> d.edge != edge).map(d -> d.id())
    if not sources.is_empty() {
        stack(
            min: if side { edge_lane() * 1dp } else { span * 1dp },
            height: if side { span * 1dp } else { edge_lane() * 1dp },
        ) {
            ui.DropTarget(
                fill_height: true,
                guide_for: sources,
                guide_end: edge == .bottom or edge == .right,
                guide_before: if s.bar_edge == .top { bar_space } else { 0.0 },
                guide_after: if s.bar_edge == .bottom { bar_space } else { 0.0 },
            ) {
                on drop(held: host.Resource): dock_drop(s, held, edge)
                ui.Drawing(
                    [],
                    meaning: .decoration,
                    width: .some(if side { edge_lane() } else { span }),
                    height: .some(if side { span } else { edge_lane() }),
                )
            }
        }
    }
}

action dock_look(s: Shell, element: Text, look: DockLook) (label: "Dock style") {
    if element == "dock" {
        s.dock_look = look
    } else if let d = s.docks.find(d -> d.id() == element) {
        d.look = look
    }
    s.tuned = true
}

// Two full tiles or three compact icons, with their caption, per column.
fn style_samples_fit(width: Float, rem: Float) -> Bool {
    if width < 320.0 { width >= 264.0 and rem <= 14.0 } else { rem <= 16.0 }
}

fn bar_name(edge: Edge) -> Text {
    if edge == .bottom { std.say("Bottom bar") } else { std.say("Top bar") }
}

fn bar_visibility_label(edge: Edge) -> Text {
    if edge == .bottom { std.say("Show the bottom bar") } else { std.say("Show the top bar") }
}

fn position_mark(edge: Edge, ink: ui.Ink, full: Bool, below_bar: Bool) -> ui.Shape {
    let inset = if full { 0.04 } else { 0.22 }
    let length = 1.0 - 2.0 * inset
    if edge == .top or edge == .bottom {
        let y = if edge == .bottom { 0.8 } else if below_bar { 0.22 } else { 0.06 }
        miniature(inset, y, length, 0.14, ink)
    } else {
        miniature(
            if edge == .left { 0.05 } else { 0.86 },
            if full { 0.21 } else { 0.3 },
            0.09,
            if full { 0.57 } else { 0.36 },
            ink,
        )
    }
}

// Draw the same arrangement in both pickers. Moving onto an occupied edge
// trades docks. A bar shares the edge, above the dock in the shell stack.
fn edge_scene(s: Shell, current: Edge, edge: Edge, bar: Bool) -> List<ui.Shape> {
    let primary = if bar {
        s.dock_edge
    } else if current == s.dock_edge {
        edge
    } else if s.dock_edge == edge { current } else { s.dock_edge }
    let menu = if bar { edge } else { s.bar_edge }
    let docks = cases(Edge)
        .filter(
            e -> (bar or e != current)
                and (s.dock_shown and s.dock_edge == e or s.docks.any(d -> d.edge == e)),
        )
        .map(e -> if not bar and e == edge { current } else { e })
    let below = (s.bar_shown or bar) and menu == .top
    let full = s.dock_fit == .full
    let marks = docks.map(e -> position_mark(e, .muted, full and e == primary, below))
    let stacked = docks.contains(Edge.bottom) or not bar and edge == .bottom
    let inset = if s.bar_fit == .full { 0.04 } else { 0.15 }
    let y = if menu == .top { 0.05 } else if stacked { 0.63 } else { 0.84 }
    let size = if s.bar_size == .small { 0.08 } else if s.bar_size == .large { 0.13 } else { 0.1 }
    let stripe = miniature(inset, y, 1.0 - 2.0 * inset, size, if bar { .accent } else { .muted })
    let backdrop = ui.Shape.rect(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.14, fill: .some(.track))
    let bars = if bar or s.bar_shown { [stripe] } else { [] }
    let chosen: List<ui.Shape> = if bar {
        []
    } else {
        [position_mark(edge, .accent, full and edge == primary, below)]
    }
    [backdrop] + marks + bars + chosen
}

view edge_positions(
    s: Shell,
    current: Edge,
    width: Float,
    height: Float,
    compact: Bool,
    bar: Bool = false,
) {
    let narrow = width < 320.0
    let caption = if bar { std.say("Bar edge") } else { std.say("Dock edge") }
    let edges = if bar { [Edge.top, Edge.bottom] } else { cases(Edge) }
    if width >= 232.0 and height >= 312.0 and space.rem <= 14.0 {
        stack(gap: .tight) {
            row(align: .center, distribute: .between) {
                ui.Text(caption, role: .caption, secondary: true)
                if narrow {
                    ui.Text(current.label(), role: .caption, lines: 1, truncate)
                }
            }
            grid(columns: if bar { 2 } else { 4 }, gap: .tight) {
                for edge in edges {
                    ui.Card(
                        accessible_name: edge.label(),
                        selected: current == edge,
                        compact: true,
                        preview: true,
                    ) {
                        on activate: move_chrome(s, s.editing, edge)
                        body: {
                            stack(gap: .tight, align: .center) {
                                ui.Drawing(
                                    edge_scene(s, current, edge, bar),
                                    meaning: .decoration,
                                    motion: .brisk,
                                    width: .some(
                                        if bar { 64.0 } else if narrow { 36.0 } else { 42.0 },
                                    ),
                                    height: .some(if narrow or bar { 32.0 } else { 26.0 }),
                                )
                                if not narrow {
                                    ui.Text(edge.label(), role: .caption, lines: 1, truncate)
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        ui.ToggleGroup(caption: caption, fill: true) {
            for edge in edges {
                ui.Segment(
                    edge.label(),
                    icon: if compact and width < 272.0 { edge.icon() },
                    chosen: current == edge,
                ) {
                    on press: move_chrome(s, s.editing, edge)
                }
            }
        }
    }
}

// Compare the same shortcuts in each style, without launching them.
view dock_styles(s: Shell, extra: Option<ExtraDock>, width: Float, height: Float) {
    let current = extra?.look ?? s.dock_look
    // Keep the style names in view below the edge picker in a shallow window.
    let narrow = width < 320.0
    // On the narrowest panels the current name moves next to the caption.
    // Preserve three full touch targets, even beside a scroll bar.
    let mini = width < 264.0 and width >= 216.0 and space.rem <= 14.0
    let minimum = if narrow and not mini { 180.0 } else { 164.0 }
    if not (mini or style_samples_fit(width, space.rem)) or height < minimum {
        ui.ToggleGroup(caption: "Dock style", fill: true) {
            for look in cases(DockLook) {
                ui.Segment(look.label(), chosen: current == look) {
                    on press: dock_look(s, s.editing, look)
                }
            }
        }
    } else {
        let edge = extra?.edge ?? s.dock_edge
        // Reserve the same space on all four edges so moving a dock
        // leaves the material picker under the pointer.
        let roomy = not narrow
            and height >= if extra == .none { 440.0 } else { 280.0 } * (space.rem / 14.0).max(1.0)
        let items = saved_shortcuts(s, extra)
            .filter(i -> extra != .none or i.pinned or s.dock_running)
            .take(3)
        stack(gap: .tight) {
            row(align: .center, distribute: .between) {
                ui.Text("Dock style", role: .caption, secondary: true)
                if mini {
                    ui.Text(current.label(), role: .caption, lines: 1, truncate)
                }
            }
            grid(columns: 3, gap: .tight) {
                for look in cases(DockLook) {
                    ui.Card(
                        accessible_name: look.label(),
                        selected: current == look,
                        preview: true,
                        compact: narrow,
                    ) {
                        on activate: dock_look(s, s.editing, look)
                        body: {
                            stack(gap: .tight, align: .center) {
                                dock_sample(
                                    items,
                                    look,
                                    edge,
                                    roomy,
                                    extra?.finish ?? s.dock_finish,
                                    extra == .none and s.dock_fit == .full,
                                    mini,
                                )
                                if not mini {
                                    ui.Text(
                                        look.label(),
                                        role: if narrow { .caption } else { .label },
                                        lines: 1,
                                        truncate,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Use the same window silhouettes as the layout picker. A change of
/// edge moves the shelf in all three samples without moving their labels.
view dock_sample(
    items: List<DockItem>,
    look: DockLook,
    edge: Edge,
    roomy: Bool,
    finish: Finish,
    full: Bool,
    mini: Bool,
) {
    let side = edge == .left or edge == .right
    // A compact shelf fits one more shortcut in the same space.
    let count = if mini { 1 } else { 2 }
    let icons = items.take(if look == .compact { count + 1 } else { count })
    if not roomy {
        row(
            height: if mini { 32dp } else { 28dp },
            align: .center,
            distribute: .center,
            gap: .tight,
        ) {
            sample_icons(icons, look)
        }
    } else {
        stack(height: 84dp, min: 70dp, max: 70dp, gap: .none) {
            ui.Swapped(shown: edge.label(), motion: .brisk) {
                if side {
                    row(align: .center, distribute: .center, gap: .tight) {
                        if edge == .right {
                            sample_windows(side)
                        }
                        sample_shelf(icons, look, side, finish, full)
                        if edge == .left {
                            sample_windows(side)
                        }
                    }
                } else {
                    stack(align: .center, gap: .tight) {
                        if edge == .bottom {
                            sample_windows(side)
                        }
                        sample_shelf(icons, look, side, finish, full)
                        if edge == .top {
                            sample_windows(side)
                        }
                    }
                }
            }
        }
    }
}

view sample_windows(side: Bool) {
    ui.Drawing(
        preview_sheet(0.23, 0.04, 0.74, 0.72, false) + preview_sheet(0.03, 0.24, 0.74, 0.72, true),
        meaning: .decoration,
        width: .some(if side { 26.0 } else { 64.0 }),
        height: .some(if side { 26.0 } else { 36.0 }),
    )
}

view sample_shelf(items: List<DockItem>, look: DockLook, side: Bool, finish: Finish, full: Bool) {
    ui.Chrome(
        shape: if full { .square } else { .rounded },
        material: if finish == .translucent { .glass } else { .calm },
    ) {
        if side {
            stack(align: .center, gap: .tight) {
                sample_icons(items, look)
            }
        } else {
            row(fill: 0, align: .center, distribute: .center, gap: .tight) {
                sample_icons(items, look)
            }
        }
    }
}

view shortcut_icon(
    item: DockItem,
    look: DockLook,
    enlarged: Bool = false,
    magnified: Bool = false,
    preview: Option<DockBadge> = .none,
    alert: Bool = false,
) {
    ui.Icon(
        if item.icon == "" { .app_window } else { item.icon },
        size: if preview != .none and look == .tiles {
            .preview
        } else if enlarged or look == .tiles and not magnified {
            .large
        } else if look == .compact { .small } else { .regular },
        count: if preview == .some(.number) { item.badge.max(1) },
        dot: preview == .some(.dot),
        alert: alert,
        tile: look == .tiles,
        clock_minute: dock_clock_minute(look, item.key, item.icon),
        calendar_day: dock_calendar_day(look, item.key, item.icon),
    )
}

view sample_icons(items: List<DockItem>, look: DockLook) {
    if items.is_empty() {
        ui.Icon(
            .app_window,
            size: if look == .compact { .small } else { .regular },
            tile: look == .tiles,
        )
    }
    for item in items {
        shortcut_icon(item, look)
    }
}

// ChromePreset labels describe the entire layout. Use the same short
// names as the workspace picker in both sizes of the inspector.
fn editor_preset_name(preset: ChromePreset) -> Text {
    if preset == .tilo {
        std.say("Tilo")
    } else {
        workspace_view_name(if preset == .macos { "macos" } else { "windows" })
    }
}

view edit_windows(s: Shell, width: Float, short: Bool) {
    let presets = [ChromePreset.macos, ChromePreset.windows, ChromePreset.tilo]
    let narrow = width < 320.0
    if not style_samples_fit(width, space.rem) {
        ui.ToggleGroup(caption: "Desktop style", fill: true) {
            for preset in presets {
                ui.Segment(editor_preset_name(preset), chosen: s.preset == preset) {
                    on press: apply(s, preset)
                }
            }
        }
    } else {
        stack(gap: .tight) {
            ui.Text("Desktop style", role: .caption, secondary: true)
            grid(columns: 3, gap: .tight) {
                for preset in presets {
                    let key = if preset == .macos {
                        "macos"
                    } else if preset == .windows { "windows" } else { "tilo" }
                    let chosen = s.preset == preset
                    let name = editor_preset_name(preset)
                    ui.Card(
                        accessible_name: name,
                        selected: chosen,
                        compact: narrow,
                        preview: true,
                    ) {
                        on activate: apply(s, preset)
                        body: {
                            stack(gap: .related, align: .center) {
                                ui.Drawing(
                                    workspace_scene(key, chosen),
                                    meaning: .decoration,
                                    motion: .brisk,
                                    width: .some(if narrow { 54.0 } else { 68.0 }),
                                    height: .some(if narrow { 33.0 } else { 42.0 }),
                                )
                                ui.Text(name, role: .label, lines: 1, truncate)
                            }
                        }
                    }
                }
            }
        }
    }
    window_button_picker(s, strip: short and width >= 284.0 and space.rem <= 14.0)
    ui.Toggle(shown: s.bar_shown, label: bar_visibility_label(s.bar_edge)) {
        on check(on): show_bar(s, on)
    }
    ui.Toggle(shown: s.dock_shown, label: "Show the dock") {
        on check(on): show_dock(s, on)
    }
}

view edit_bar(s: Shell, width: Float, height: Float, compact: Bool) {
    ui.Toggle(shown: s.bar_shown, label: bar_visibility_label(s.bar_edge)) {
        on check(on): show_bar(s, on)
    }
    edge_positions(s, s.bar_edge, width, height, compact, bar: true)
    ui.ToggleGroup(caption: "Bar fit", fill: true) {
        for fit in cases(Fit) {
            ui.Segment(fit.label(), chosen: s.bar_fit == fit) {
                on press: set_bar_fit(s, fit)
            }
        }
    }
    ui.ToggleGroup(caption: "Bar material", fill: true) {
        for finish in cases(Finish) {
            ui.Segment(finish.label(), chosen: s.bar_finish == finish) {
                on press: set_bar_finish(s, finish)
            }
        }
    }
    ui.ToggleGroup(caption: "Bar size", fill: true) {
        for size in cases(Size) {
            ui.Segment(size.label(), chosen: s.bar_size == size) {
                on press: set_bar_size(s, size)
            }
        }
    }
    showing_options(s, bar: true)
}

/// Keep every app in place as the person pins and unpins it. The live
/// shelf shows the result, including the order in which apps were added.
view shortcut_picker(s: Shell, extra: Option<ExtraDock>, columns: Int, query: Text, dense: Bool) {
    let look = extra?.look ?? s.dock_look
    let saved = saved_shortcuts(s, extra)
    let launcher = device.App(
        key: "launcher",
        name: std.say("Launcher"),
        icon: "layout-grid",
        category: "system",
    )
    let needle = query.trim().lower()
    let entries = [launcher].filter(a -> a.name.lower().contains(needle) or a.key.contains(needle))
        + apps_matching(query).filter(entry -> entry.key != "launcher" and entry.key.trim() != "")
    if entries.is_empty() {
        ui.EmptyState("No matching apps", icon: .search, inline: true)
    }
    grid(columns: columns, gap: .sibling) {
        for entry in entries {
            let held = saved.find(i -> i.key == entry.key)
            ui.Card(accessible_name: entry.name, selected: held != .none, compact: true) {
                on activate: if let d = extra {
                    if let item = held {
                        remove_shortcut(d, item)
                    } else {
                        add_shortcut(d, entry.key, entry.name, entry.icon)
                    }
                } else if entry.key == "launcher" {
                    set_dock_launcher(s, held == .none)
                } else if let item = held {
                    unpin(s, item)
                } else {
                    pin(s, entry.key, entry.name, entry.icon)
                }
                body: {
                    if columns == 1 {
                        // At large type or beside a side dock, spend the row on the name.
                        // Reserve the check column so toggling never moves the next row.
                        row(align: .center, gap: .related, padding: .tight) {
                            ui.Icon(
                                if entry.icon == "" { .app_window } else { entry.icon },
                                size: .large,
                                tile: look == .tiles,
                                clock_minute: dock_clock_minute(look, entry.key, entry.icon),
                                calendar_day: dock_calendar_day(look, entry.key, entry.icon),
                            )
                            ui.Text(entry.name, role: .label, lines: 2, truncate, fill)
                            ui.Icon(
                                if held != .none { .check } else { .plus },
                                size: .small,
                                accent: held != .none,
                                secondary: held == .none,
                            )
                        }
                    } else {
                        layers {
                            stack(
                                align: .center,
                                gap: if dense { .tight } else { .related },
                                padding: if dense { .none } else { .tight },
                            ) {
                                ui.Icon(
                                    if entry.icon == "" { .app_window } else { entry.icon },
                                    size: if look == .tiles { .preview } else { .large },
                                    tile: look == .tiles,
                                    clock_minute: dock_clock_minute(look, entry.key, entry.icon),
                                    calendar_day: dock_calendar_day(look, entry.key, entry.icon),
                                )
                                ui.Text(entry.name, role: .label, lines: 2, truncate)
                            }
                            if held != .none {
                                stack(at: .top_trailing) {
                                    ui.Icon(.check, size: .small, accent: true)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Show the same wave as the preset cards while the slider has the
/// pointer. Each lane stays in place as the artwork underneath it grows.
view magnification_sample(s: Shell, extra: Option<ExtraDock>, width: Float) {
    state hovered: Option<Int> = .none
    state picked_key: Text = ""
    let room = (width - 32.0) / space.rem
    let limit = if room >= 20.0 { 5 } else if room >= 9.5 { 3 } else if room >= 6.3 { 2 } else { 1 }
    let items = saved_shortcuts(s, extra)
        .filter(i -> extra != .none or i.pinned or s.dock_running)
        .take(limit)
    let look = extra?.look ?? s.dock_look
    let zoom = extra?.zoom ?? if s.dock_zoom { s.dock_zoom_amount } else { 0.0 }
    let count = items.len().max(1)
    let slots = [0, 1, 2, 3, 4].take(count)
    let middle = if count >= 4 { 2 } else if count > 1 { 1 } else { 0 }
    // A tap keeps that shortcut raised while the person adjusts the
    // slider. Follow its key through reordering, never a stale position.
    let picked = items.map(i -> i.key).index_of(picked_key) ?? middle
    let active = if let slot = hovered { if slot < count { slot } else { picked } } else { picked }
    // The floating shelf concentrates high zoom on the pointed tile.
    // Each adjacent tile takes half the travel left after the peak.
    let face = dock_face(dock_button_size(s, extra)) * (extra?.scale ?? s.dock_scale)
    let shoulder = if look == .tiles {
        (1.35 * face / (face + 4.0) - zoom).max(0.0).min(zoom) * 0.5
    } else { zoom * 0.5 }
    let pitch = if count == 5 { 2.6 } else { 3.15 }
    let span = pitch * count.to_float()
    let scale = if count < 5 { 1.0 } else if look == .tiles { 0.92 } else { 0.82 }
    row(align: .center, gap: .tight, wrap: true) {
        ui.Text("Magnification", role: .label, fill)
        layers {
            row(
                min: span * 1rem,
                max: span * 1rem,
                height: 4.5rem,
                align: .center,
                distribute: .center,
            ) {
                ui.Chrome(
                    shape: if extra == .none and s.dock_fit == .full {
                        .square
                    } else { .rounded },
                    material: if (extra?.finish ?? s.dock_finish) == .translucent {
                        .glass
                    } else { .calm },
                ) {
                    row(align: .end, gap: .none, distribute: .center, fill: 0) {
                        for slot in slots {
                            let rise = if slot == active {
                                zoom
                            } else if slot == active - 1 or slot == active + 1 {
                                shoulder
                            } else { 0.0 }
                            row(
                                min: pitch * 1rem,
                                max: pitch * 1rem,
                                height: 2rem,
                                align: .end,
                                distribute: .center,
                            ) {
                                ui.Magnify(scale: scale, zoom: 0.0, growth: rise) {
                                    if let item = items.at(slot) {
                                        shortcut_icon(item, look, magnified: true)
                                    } else {
                                        ui.Icon(.app_window, tile: look == .tiles)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if count > 1 {
                ui.Drawing(
                    slots.map(
                        i -> ui.Shape.rect(
                            x: i.to_float() / count.to_float(),
                            y: 0.0,
                            w: 1.0 / count.to_float(),
                            h: 1.0,
                            fill: .none,
                            stroke: .none,
                        ),
                    ),
                    meaning: .picture,
                    label: .some("Magnification preview"),
                    width: .some(span * space.rem),
                    height: .some(4.5 * space.rem),
                ) {
                    on hover(at): set(hovered, at)
                    on press(at: Int): set(picked_key, items.at(at)?.key ?? "")
                }
            }
        }
    }
}

view extra_options(s: Shell, d: ExtraDock, page: Int, width: Float) {
    if page == 1 {
        dock_size_options(s, .some(d))
        ui.Text("Icon size", role: .label)
        ui.Slider(
            bind: d.scale,
            min: 0.8,
            max: 2.0,
            step: 0.01,
            label: "Icon size",
            percentage: true,
            shows_value: true,
        )
        magnification_sample(s, .some(d), width)
        ui.Slider(
            bind: d.zoom,
            min: 0.0,
            max: 1.5,
            step: 0.05,
            label: "Magnification",
            percentage: true,
            shows_value: true,
        )
    } else if page == 0 {
        ui.ToggleGroup(caption: "Dock material", fill: true) {
            for finish in cases(Finish) {
                ui.Segment(finish.label(), chosen: d.finish == finish) {
                    on press: finish_dock(d, finish)
                }
            }
        }
    }
    let saved = saved_shortcuts(s, .some(d))
    if page == 2 or saved.is_empty() {
        ui.Button("Add shortcut", icon: .plus) {
            on press: choose_shortcuts(s, d.id())
        }
        ui.DragRun(axis: .vertical, align: .stretch) {
            on drop(item: DockItem, at: Int): arrange_shortcut(d, item, at)
            for item in saved {
                shortcut_row(s, item, .some(d))
            }
        }
    }
    if page == 2 {
        ui.Button("Remove dock", icon: .trash_2) {
            on press: remove_dock(s, d)
        }
    }
}

/// Show the same app artwork and style in the inspector and the live dock.
/// The drag handle belongs to the list, so this preview never launches the app.
view shortcut_row(s: Shell, item: DockItem, extra: Option<ExtraDock>) {
    let look = extra?.look ?? s.dock_look
    let title = dock_item_name(item)
    ui.DragItem(item, title: title) {
        on activate: edit_desktop(
            s,
            if let d = extra { d.id() } else { "dock" },
            shortcut: item.key,
        )
        row(align: .center, gap: .related, padding: .tight) {
            shortcut_icon(item, look)
            ui.Text(title, lines: 1, truncate, fill)
            if extra != .none or item.key != "launcher" {
                ui.Button("Remove", icon: .x, icon_only: true, role: .plain) {
                    on press: if let d = extra { remove_shortcut(d, item) } else { unpin(s, item) }
                }
            }
        }
    }
}

fn dock_name(edge: Edge) -> Text {
    if edge == .left {
        std.say("Left dock")
    } else if edge == .right {
        std.say("Right dock")
    } else if edge == .top { std.say("Top dock") } else { std.say("Bottom dock") }
}

view shortcut_destination(s: Shell, item: DockItem, extra: Option<ExtraDock>) {
    let edge = extra?.edge ?? s.dock_edge
    let destination = if let d = extra { d.id() } else { "dock" }
    let label = if edge == .left {
        std.say("To left dock")
    } else if edge == .right {
        std.say("To right dock")
    } else if edge == .top { std.say("To top dock") } else { std.say("To bottom dock") }
    ui.Button(label, icon: edge.icon()) {
        on press: transfer_shortcut(s, s.editing, destination, item.key)
    }
}

// Move only a saved shortcut. Resolve both docks again at activation, so
// a menu left open across a removal cannot discard the original shortcut.
action transfer_shortcut(s: Shell, source: Text, destination: Text, key: Text) (
    label: "Move to dock",
) {
    if source == destination or key == "launcher" {
        return
    }
    let from_dock = s.docks.find(d -> d.id() == source)
    let held: Option<DockItem> = if source == "dock" {
        s.dock_items.find(i -> i.key == key)
    } else if let d = from_dock { d.items.find(i -> i.key == key) } else { .none }
    if let item = held {
        if destination == "dock" {
            if not s.dock_shown or s.dock_items.any(i -> i.key == key) {
                return
            }
            s.dock_items.move(item, to: s.dock_items.count())
        } else if let to_dock = s.docks.find(d -> d.id() == destination) {
            if to_dock.items.any(i -> i.key == key) {
                return
            }
            to_dock.items.move(item, to: to_dock.items.count())
        } else {
            return
        }
        s.tuned = true
        edit_desktop(s, destination, shortcut: key)
    }
}

action set_shortcut_badge(item: DockItem, style: DockBadge) (label: "Shortcut badge") {
    item.badge_style = style
}

// Resolve the current row every time. A reorder or a removal on another
// device must never make the inspector act on the old slot's new occupant.
view shortcut_tools(
    s: Shell,
    item: DockItem,
    extra: Option<ExtraDock>,
    keys: List<Text>,
    compact: Bool,
    samples: Bool,
    width: Float,
) {
    let at = keys.index_of(item.key) ?? -1
    let edge = extra?.edge ?? s.dock_edge
    let side = edge == .left or edge == .right
    let look = extra?.look ?? s.dock_look
    let remove = if let d = extra {
        remove_shortcut(d, item).then(edit_desktop(s, s.editing))
    } else if item.key == "launcher" {
        set_dock_launcher(s, false).then(edit_desktop(s, "dock"))
    } else {
        unpin(s, item).then(edit_desktop(s, "dock"))
    }
    let narrow = width < 32.0 + 14.0 * space.rem
    row(align: .center, gap: .related) {
        ui.Button("Back to dock", icon: .arrow_left, role: .plain, icon_only: true) {
            on press: edit_desktop(s, s.editing)
        }
        // At larger text sizes the selected tile is already visible
        // beside the panel. Give its name the space between both buttons.
        if not samples and (not compact or width >= 128.0 + 6.0 * space.rem) {
            shortcut_icon(item, look, enlarged: true)
        }
        ui.Text(dock_item_name(item), role: .heading, fill, lines: 2, truncate)
        if compact and at >= 0 {
            ui.Button("Remove shortcut", icon: .pin_off, role: .plain, icon_only: true) {
                on press: remove
            }
        }
    }
    if at >= 0 {
        let earlier = if let d = extra {
            arrange_shortcut(d, item, at - 1)
        } else { place_item(s, item, at - 1) }
        let later = if let d = extra {
            arrange_shortcut(d, item, at + 1)
        } else { place_item(s, item, at + 1) }
        item_position(at, keys.len(), side, narrow, earlier, later)
        if item.key != "launcher" {
            if samples {
                // The count is a preview, including when this app has no
                // unread activity. Never write sample data to the shortcut.
                let windows = dock_windows(item.key)
                stack(gap: .tight) {
                    ui.Text("Badge preview", role: .caption, secondary: true)
                    grid(columns: 3, gap: .tight) {
                        for style in cases(DockBadge) {
                            ui.Card(
                                accessible_name: style.label(),
                                selected: style == item.badge_style,
                                compact: true,
                                preview: true,
                            ) {
                                on activate: set_shortcut_badge(item, style)
                                body: {
                                    stack(align: .center, gap: .tight) {
                                        row(height: 52dp, align: .center, distribute: .center) {
                                            shortcut_icon(
                                                item,
                                                look,
                                                enlarged: true,
                                                preview: .some(style),
                                                alert: dock_attention(item, windows, style),
                                            )
                                        }
                                        ui.Text(style.label(), role: .caption, lines: 1, truncate)
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                ui.ToggleGroup(caption: "Badge", fill: true) {
                    for style in cases(DockBadge) {
                        ui.Segment(style.label(), chosen: style == item.badge_style) {
                            on press: set_shortcut_badge(item, style)
                        }
                    }
                }
            }
        }
        let others = s.docks.filter(
            d -> d.id() != s.editing and not d.items.any(i -> i.key == item.key),
        )
        let main = extra != .none and s.dock_shown and not s.dock_items.any(i -> i.key == item.key)
        if item.key != "launcher" and (main or not others.is_empty()) {
            if main and others.is_empty() or not main and others.count() == 1 {
                shortcut_destination(s, item, others.first())
            } else {
                ui.MenuButton("Move to dock", icon: .arrow_up_down) {
                    if main {
                        ui.MenuItem(dock_name(s.dock_edge), icon: s.dock_edge.icon()) {
                            on choose: transfer_shortcut(s, s.editing, "dock", item.key)
                        }
                    }
                    for other in others {
                        ui.MenuItem(dock_name(other.edge), icon: other.edge.icon()) {
                            on choose: transfer_shortcut(s, s.editing, other.id(), item.key)
                        }
                    }
                }
            }
        }
        if not compact {
            ui.Button("Remove shortcut", icon: .pin_off, role: .plain) {
                on press: remove
            }
        }
    } else {
        ui.Button("Pin to the dock", icon: .pin) {
            on press: pin(s, item.key, item.title, item.icon)
        }
    }
}

view edit_dock(s: Shell, page: Int, width: Float) {
    if page == 0 {
        ui.Toggle(shown: s.dock_shown, label: "Show the dock") {
            on check(on): show_dock(s, on)
        }
        ui.ToggleGroup(caption: "Dock fit", fill: true) {
            for fit in cases(Fit) {
                ui.Segment(fit.label(), chosen: s.dock_fit == fit) {
                    on press: set_dock_fit(s, fit)
                }
            }
        }
        ui.ToggleGroup(caption: "Dock material", fill: true) {
            for finish in cases(Finish) {
                ui.Segment(finish.label(), chosen: s.dock_finish == finish) {
                    on press: set_dock_finish(s, finish)
                }
            }
        }
        showing_options(s)
    } else if page == 1 {
        dock_size_options(s)
        let size_label = if s.dock_auto_fit and s.dock_fit == .floating {
            std.say("Maximum icon size")
        } else { std.say("Icon size") }
        ui.Text(size_label, role: .label)
        ui.Slider(
            bind: s.dock_scale,
            min: 0.8,
            max: 2.0,
            step: 0.01,
            label: size_label,
            percentage: true,
            shows_value: true,
        )
        dock_behavior(s, width)
    } else {
        ui.Button("Add shortcut", icon: .plus) {
            on press: choose_shortcuts(s, "dock")
        }
        dock_contents(s)
    }
}

/// The inspector lives above the work. Changes apply to the shell as they are made.
// Use the desktop's offer. The inspector itself is always a narrow column.
view desktop_editor(
    s: Shell,
    compact: Bool,
    room: Float,
    height_px: Float,
    previewing: State<Text>,
) {
    // Keep the inspector's place when moving it to the other side of the screen.
    state dock_page: Int = 0
    state bar_page: Int = 0
    state preview_shortcut: Text = ""
    let wide = not compact and room >= 1060.0
    // Tall tablets use touch-sized controls. Allow the last visibility
    // setting to fit without scrolling, keeping the same dock clearance.
    let limit = if not compact and not wide { 520.0 } else { 480.0 }
    // A horizontal shelf can reach 96 points plus its rim and grip.
    // Reserve that height on both sides of the centred touch inspector,
    // even before resizing, so its slider stays under the finger.
    let folded = compact and fold_side_docks(s, room)
    let horizontal = folded
        or s.dock_shown and (s.dock_edge == .bottom or s.dock_edge == .top)
        or s.docks.any(d -> d.edge == .bottom or d.edge == .top)
    let clearance_y = if not compact { 350.0 } else if horizontal { 384.0 } else { 304.0 }
    let viewport = (height_px - clearance_y).max(100.0).min(limit)
    let element = if s.editing != "" { s.editing } else { previewing }
    let selected = s.docks.find(d -> d.id() == element)
    // The main dock stays on its edge. The other side dock moves
    // below the document on narrow phones, even while swapping edges.
    let current = if element == "bar" {
        s.bar_edge
    } else if let d = selected {
        if folded and (d.edge == .left or d.edge == .right) { Edge.bottom } else { d.edge }
    } else { s.dock_edge }
    // At phone widths, favour a clear view of the selected edge. A
    // centred inspector can cover half of a side dock on these screens.
    let has_left = if folded { s.dock_edge == .left } else { side_reserved(s, .left, compact) }
    let has_right = if folded { s.dock_edge == .right } else { side_reserved(s, .right, compact) }
    let leading = current == .left or current != .right and has_left
    let trailing = current == .right or current != .left and has_right
    let width = if compact { 288.0 } else { 364.0 }
    // Keep the live workspace usable. Stay clear of a bottom bar or a short window.
    let low = s.editing == "" and height_px >= 440.0 and not (s.bar_shown and s.bar_edge == .bottom)
    let preview_inset = if not low {
        0.0
    } else {
        let bottom = s.docks.find(d -> d.edge == .bottom)
        let scale = if s.dock_shown and s.dock_edge == .bottom {
            s.dock_scale
        } else { bottom?.scale ?? 0.0 }
        let foot = if scale > 0.0 { 40.0 + 48.0 * scale } else { 16.0 }
        if folded and not join_side_docks(s, room) {
            let left = s.docks.find(d -> d.edge == .left)?.scale ?? 0.0
            let right = s.docks.find(d -> d.edge == .right)?.scale ?? 0.0
            foot + 40.0 + 48.0 * left.max(right)
        } else { foot }
    }
    let side = if compact { side_face(s, room) } else { 0.0 }
    // At large text sizes the grip and menu need the last four points
    // of clearance on each side to keep the full touch targets.
    let clearance = if space.rem > 16.0 { 20.0 } else { 24.0 }
    let between = room - 2.0 * (side + clearance)
    if compact and has_left and has_right and between >= 176.0 {
        stack(at: if low { .bottom } else { .center }) {
            edit_panel(
                s,
                compact,
                viewport,
                width.min(between),
                previewing,
                preview_shortcut,
                dock_page,
                bar_page,
                preview_inset,
            )
        }
    } else if compact and (leading or trailing) {
        stack(
            at: if low {
                if leading { .bottom_trailing } else { .bottom_leading }
            } else if leading { .trailing } else { .leading },
            padding: if room < 350.0 { .related } else { .group },
        ) {
            edit_panel(
                s,
                compact,
                viewport,
                width.min((room - side - 56.0).max(216.0)),
                previewing,
                preview_shortcut,
                dock_page,
                bar_page,
                preview_inset,
            )
        }
    } else if not wide and (compact or room < 740.0 or has_left and has_right) {
        stack(at: if low { .bottom } else { .center }) {
            edit_panel(
                s,
                compact,
                viewport,
                width,
                previewing,
                preview_shortcut,
                dock_page,
                bar_page,
                preview_inset,
            )
        }
    } else {
        // On tablets leave one side of the application visible for comparison.
        // Leave the edge drop lane clear, including when a handle other
        // than the selected one is picked up. Keep the panel still on drag.
        let left = current == .right or trailing and not leading
        stack(
            at: if low {
                if left { .bottom_leading } else { .bottom_trailing }
            } else if left { .leading } else { .trailing },
            padding: .related,
        ) {
            row(fill: 0, align: .center, gap: .none) {
                if left {
                    stack(min: edge_lane() * 1dp) {
                    }
                }
                edit_panel(
                    s,
                    compact,
                    viewport,
                    width,
                    previewing,
                    preview_shortcut,
                    dock_page,
                    bar_page,
                    preview_inset,
                )
                if not left {
                    stack(min: edge_lane() * 1dp) {
                    }
                }
            }
        }
    }
}

fn inspected_shortcut(s: Shell, extra: Option<ExtraDock>, key: Text) -> Option<DockItem> {
    if key == "" {
        .none
    } else if let d = extra {
        d.items.find(i -> i.key == key)
    } else {
        s.dock_items.find(i -> i.key == key) ?? unfiled_running(s).find(i -> i.key == key)
    }
}

view item_position(at: Int, total: Int, side: Bool, narrow: Bool, earlier: Action, later: Action) {
    row(align: .center, gap: .related, wrap: true) {
        if not narrow {
            ui.Text("Position", role: .label)
        }
        spacer
        row(align: .center, gap: .related, fill: 0) {
            ui.Button(
                "Move earlier",
                icon: if side { .arrow_up } else { .arrow_left },
                icon_only: true,
                enabled: at > 0,
                description: if at == 0 { "Already first" } else { "Move earlier" },
            ) {
                on press: earlier
            }
            ui.Text("{at + 1} / {total}", role: .caption, numeric: true)
            ui.Button(
                "Move later",
                icon: if side { .arrow_down } else { .arrow_right },
                icon_only: true,
                enabled: at + 1 < total,
                description: if at + 1 == total { "Already last" } else { "Move later" },
            ) {
                on press: later
            }
        }
        if narrow {
            spacer
        }
    }
}

/// Resolve each neighbour in the visible order. Crossing a hidden item
/// alone would leave the live bar still after a press.
view bar_item_tools(s: Shell, part: BarPart, page: State<Int>) {
    let keys = s.bar_parts.map(p -> p.id())
    let visible = s.bar_parts.filter(p -> p.shown or p == part).map(p -> p.id())
    let at = visible.index_of(part.id()) ?? 0
    row(align: .center, gap: .related) {
        ui.Button("Items", icon: .arrow_left, role: .plain) {
            on press: edit_desktop(s, "bar").then(set(page, 1))
        }
    }
    part_row(s, part)
    if part.shown {
        let previous = keys.index_of(visible.at(at - 1) ?? "") ?? 0
        let next = keys.index_of(visible.at(at + 1) ?? "") ?? keys.len() - 1
        item_position(
            at,
            visible.len(),
            false,
            space.compact,
            place_part(s, part, previous),
            place_part(s, part, next),
        )
    }
}

view edit_panel(
    s: Shell,
    compact: Bool,
    viewport: Float,
    width: Float,
    previewing: State<Text>,
    preview_shortcut: State<Text>,
    dock_page: State<Int>,
    bar_page: State<Int>,
    preview_inset: Float,
) {
    state preview_picker: Bool = false
    state app_filter: Text = ""
    let desktop = s.editing == "windows" or s.editing == "layout"
    let dock_selected = not desktop and s.editing != "bar"
    // The bar and a dock may occupy the same edge. Shift the inspector
    // towards the free edge, or shorten the scrolling page if both are full.
    // When editing the bar, reserve both possible placements. Moving it
    // must leave the edge choices under the pointer, even with a hidden bar.
    let top = s.dock_shown and s.dock_edge == .top or s.docks.any(d -> d.edge == .top)
    let bottom = s.dock_shown and s.dock_edge == .bottom or s.docks.any(d -> d.edge == .bottom)
    let editing_bar = s.editing == "bar"
    let anchor = if editing_bar and top != bottom {
        if top { Edge.top } else { Edge.bottom }
    } else { s.bar_edge }
    let at_bar = if anchor == .top { top } else { bottom }
    let stacked = (s.bar_shown or editing_bar) and at_bar
    // A centred inspector moves half the height of the spacer.
    let stack_clearance = if compact { 116.0 } else { 160.0 }
    let opposite = if anchor == .top { Edge.bottom } else { Edge.top }
    let both = if opposite == .top { top } else { bottom }
    // A bar alone needs less clearance than a full-size dock. In a shallow
    // desktop borrow up to 44 points there for the style previews, keeping
    // the panel's opposite edge still as the dock grows.
    // A short touch inspector also has a 44-point row of tabs.
    // Only borrow from the bar when the opposite dock reserved the space.
    let extra_room = if compact and not at_bar and both {
        (228.0 - viewport).max(0.0).min(44.0).min((viewport - 124.0).max(0.0))
    } else if not compact and not at_bar {
        (164.0 - viewport).max(0.0).min(44.0).min(2.0 * (viewport - 100.0))
    } else { 0.0 }
    // Split clearance between shortening the page and moving it, so the
    // opposite edge still has room for the bar when it moves there.
    let shorten = if stacked and both {
        stack_clearance
    } else if stacked and editing_bar and not compact { 64.0 } else { 0.0 }
    let shift = if stacked { stack_clearance - shorten } else { extra_room }
    let spacer_edge = if extra_room > 0.0 { opposite } else { anchor }
    let available = if shorten > 0.0 {
        (viewport - shorten).max(124.0)
    } else { viewport + extra_room }
    let free = cases(Edge)
        .filter(edge -> edge != s.dock_edge and not s.docks.any(d -> d.edge == edge))
    let selected = s.docks.find(d -> d.id() == s.editing)
    let picked = if dock_selected {
        inspected_shortcut(s, selected, s.editing_shortcut)
    } else { .none }
    let bar_item = if s.editing == "bar" {
        s.bar_parts.find(p -> p.id() == s.editing_shortcut)
    } else { .none }
    let choosing = dock_selected and s.choosing_shortcuts
    let styling = dock_selected and not choosing and picked == .none and dock_page == 0
    let columns = if width >= 32.0 + 21.0 * space.rem {
        3
    } else if width >= 32.0 + 14.0 * space.rem { 2 } else { 1 }
    // Keep the filter above the scrolling cards. Use the unfiltered count
    // so the inspector stays put when there is a single match.
    let filterable = choosing and device.apps.installed.len() + 1 > columns * 3
    let room = if desktop or compact and (s.editing == "bar" or dock_selected and picked == .none) {
        (available - 44.0).max(100.0)
    } else { available }
    // Fit two complete rows on short phones without shrinking the icons.
    let dense = compact or room < 16.0 * space.rem
    // Size the extra dock inspector for the longest of its three pages.
    // Keep the tabs still when switching, and scroll long shortcut lists.
    let item_room = if compact {
        if s.docks.is_empty() { 112.0 } else { 168.0 }
    } else { 160.0 }
    // Keep the transfer and remove actions reachable even on a short
    // phone. At large type, give all available width to the labels.
    let samples = picked != .none
        and picked?.key != .some("launcher")
        and picked?.pinned == .some(true)
        and width >= 264.0
        and space.rem <= 14.0
        and room >= item_room + 120.0
    let page_height = if desktop {
        // Keep the tab buttons stationary when the page changes.
        let height = if compact { 368.0 } else { 404.0 }
        room.min(height * (space.rem / 14.0).max(1.0))
    } else if choosing {
        // Keep the header fixed and let a short list uncover the desktop.
        // Selecting a tile never changes the number of rows.
        let rows = ((device.apps.installed.len() + 1).to_float() / columns.to_float()).ceil()
        // A single line and its icon share a touch target in the list.
        let pitch = if columns == 1 {
            (3.0 * space.rem).max(64.0)
        } else if dense { 7.0 * space.rem } else { 8.0 * space.rem }
        room.min(rows.to_float() * pitch)
    } else if let part = bar_item {
        let rows = if part.shown { 3.0 } else { 2.0 }
        let pitch = if compact { 56.0 } else { 40.0 }
        room.min(rows * pitch * (space.rem / 14.0).max(1.0))
    } else if picked != .none {
        // A single dock has no transfer action below the badge choices.
        let badge = if samples {
            120.0
        } else if picked?.key != .some("launcher") { 72.0 } else { 0.0 }
        room.min((item_room + badge) * (space.rem / 14.0).max(1.0))
    } else if let d = selected {
        let row = if compact { 72.0 } else { 58.0 }
        let tools = if compact { 332.0 } else { 312.0 }
        let items = row * (2.0 + saved_shortcuts(s, .some(d)).len().to_float())
        room.min(tools.max(items) * (space.rem / 14.0).max(1.0))
    } else { room }
    // Keep a way back on screen while inspecting the dock at full size.
    // A dock removed during preview no longer has an inspector.
    if s.editing == "" {
        let resume = if previewing == "windows"
            or previewing == "layout"
            or previewing == "bar"
            or s.docks.any(d -> d.id() == previewing) {
            previewing
        } else { "dock" }
        // A removed dock must never select a same-named item on the primary dock.
        let shortcut = if resume == "bar" {
            s.bar_parts.find(p -> p.id() == preview_shortcut)?.id() ?? ""
        } else if resume == previewing {
            inspected_shortcut(s, s.docks.find(d -> d.id() == resume), preview_shortcut)?.key ?? ""
        } else { "" }
        stack(gap: .none) {
            ui.FloatingPanel(width: width.min(208.0)) {
                body: {
                    row(align: .center, distribute: .center) {
                        ui.Button("Edit desktop", icon: .sliders_horizontal, role: .plain) {
                            on press: if preview_picker and resume == previewing {
                                choose_shortcuts(s, resume).then(set(previewing, ""))
                            } else {
                                edit_desktop(s, resume, shortcut).then(set(previewing, ""))
                            }
                        }
                        ui.Button("Done", icon: .check, icon_only: true, role: .primary) {
                            on press: set(previewing, "")
                        }
                    }
                }
            }
            if preview_inset > 0.0 {
                stack(height: preview_inset * 1dp) {
                }
            }
        }
    } else {
        stack(max: 1dp * width, min: 1dp * width, gap: .none) {
            if shift > 0.0 and spacer_edge == .top {
                stack(height: shift * 1dp) {
                }
            }
            ui.FloatingPanel(width: width) {
                header: {
                    row(gap: if width < 216.0 { .none } else { .tight }, align: .center) {
                        let active = if desktop {
                            std.say("Desktop")
                        } else if s.editing == "bar" {
                            bar_name(s.bar_edge)
                        } else {
                            if not compact and not s.docks.is_empty() {
                                dock_name(selected?.edge ?? s.dock_edge)
                            } else if let extra = selected {
                                extra.edge.label()
                            } else { std.say("Dock") }
                        }
                        // Move the selected element from the inspector on small screens.
                        // The dock keeps its real size and every shortcut stays reachable.
                        let grip = compact and not desktop
                        if grip {
                            let address = if s.editing == "bar" {
                                viewing.id()
                            } else if let d = selected { d.id() } else { s.id() }
                            editor_handle(s, s.editing, address, active)
                        }
                        let preview = set(preview_shortcut, bar_item?.id() ?? picked?.key ?? "")
                            .then(set(preview_picker, choosing))
                            .then(set(previewing, s.editing))
                            .then(finish_editing(s))
                        // Keep the full drag target beside the edge name as text grows.
                        let inline_preview = width
                            >= 244.0 + if grip { 8.0 * (space.rem - 14.0).max(0.0) } else { 0.0 }
                        let inline_add = width >= 272.0 and not grip
                        ui.MenuButton(active, role: .plain) {
                            ui.MenuItem("Desktop", checked: desktop) {
                                on choose: edit_desktop(s, "layout")
                            }
                            ui.MenuItem(bar_name(s.bar_edge), checked: s.editing == "bar") {
                                on choose: edit_desktop(s, "bar")
                            }
                            ui.MenuItem(
                                if s.docks.is_empty() {
                                    std.say("Dock")
                                } else { dock_name(s.dock_edge) },
                                icon: s.dock_edge.icon(),
                                checked: s.editing == "dock",
                            ) {
                                on choose: edit_desktop(s, "dock")
                            }
                            for d in s.docks {
                                ui.MenuItem(
                                    dock_name(d.edge),
                                    icon: d.edge.icon(),
                                    checked: s.editing == d.id(),
                                ) {
                                    on choose: edit_desktop(s, d.id())
                                }
                            }
                            if not inline_preview {
                                ui.MenuItem("Preview", icon: .eye) {
                                    on choose: preview
                                }
                            }
                            if not inline_add {
                                for edge in free {
                                    ui.MenuItem(
                                        dock_name(edge),
                                        group: "Add dock",
                                        icon: edge.icon(),
                                    ) {
                                        on choose: add_dock(s, edge)
                                    }
                                }
                            }
                        }
                        spacer()
                        if inline_preview {
                            ui.Button("Preview", icon: .eye, icon_only: true, role: .plain) {
                                on press: preview
                            }
                        }
                        if inline_add and not free.is_empty() {
                            ui.MenuButton("Add dock", icon: .plus, icon_only: true) {
                                for edge in free {
                                    ui.MenuItem(dock_name(edge), icon: edge.icon()) {
                                        on choose: add_dock(s, edge)
                                    }
                                }
                            }
                        }
                        ui.Button(
                            "Done",
                            icon: if compact { .check },
                            icon_only: compact,
                            role: .primary,
                        ) {
                            on press: set(previewing, "").then(finish_editing(s))
                        }
                    }
                }
                body: {
                    stack(gap: .related) {
                        // Keep the section switch reachable above a long list of shortcuts.
                        if desktop {
                            ui.ToggleGroup(fill: true) {
                                ui.Segment("Layout", chosen: s.editing == "layout") {
                                    on press: edit_desktop(s, "layout")
                                }
                                ui.Segment("Style", chosen: s.editing == "windows") {
                                    on press: edit_desktop(s, "windows")
                                }
                            }
                        } else if choosing {
                            row(align: .center, gap: .related) {
                                ui.Button(
                                    "Back to dock",
                                    icon: .arrow_left,
                                    role: .plain,
                                    icon_only: true,
                                ) {
                                    on press: set(app_filter, "")
                                        .then(
                                            edit_desktop(s, s.editing),
                                        )
                                        .then(
                                            set(dock_page, 2),
                                        )
                                }
                                if filterable {
                                    ui.TextInput(
                                        bind: app_filter,
                                        placeholder: "Filter apps",
                                        placeholder_icon: .search,
                                        fill,
                                    ) {
                                        on cancel: set(app_filter, "")
                                    }
                                    if app_filter != "" {
                                        ui.Button(
                                            "Clear filter",
                                            icon: .x,
                                            icon_only: true,
                                            role: .plain,
                                        ) {
                                            on press: set(app_filter, "")
                                        }
                                    }
                                } else {
                                    ui.Text(
                                        "Dock shortcuts",
                                        role: .heading,
                                        lines: 1,
                                        truncate,
                                        fill,
                                    )
                                }
                            }
                        } else if s.editing == "bar" and bar_item == .none {
                            ui.ViewTabs(label: bar_name(s.bar_edge), selected: bar_page) {
                                ui.Segment("Style")
                                ui.Segment("Items")
                                on change(i): set(bar_page, i)
                            }
                        } else if dock_selected and picked == .none {
                            ui.ViewTabs(label: "Dock", selected: dock_page) {
                                ui.Segment("Style")
                                ui.Segment("Size")
                                ui.Segment("Items")
                                on change(i): set(dock_page, i)
                            }
                        }
                        // Bound the transition itself so neither settings
                        // page can grow the inspector beyond the viewport.
                        stack(height: 1dp * page_height, gap: .none) {
                            ui.Swapped(
                                shown: if choosing {
                                    "{s.editing}/apps"
                                } else if dock_selected {
                                    "{s.editing}/{dock_page}/{s.editing_shortcut}"
                                } else if s.editing == "bar" {
                                    "bar/{bar_page}/{s.editing_shortcut}"
                                } else { s.editing },
                                motion: .brisk,
                                fill,
                            ) {
                                scroll(height: 1dp * page_height) {
                                    stack(
                                        gap: if compact and (styling or picked != .none) {
                                            .tight
                                        } else { .related },
                                    ) {
                                        if choosing {
                                            shortcut_picker(
                                                s,
                                                selected,
                                                columns,
                                                if filterable { app_filter } else { "" },
                                                dense,
                                            )
                                        } else if let part = bar_item {
                                            bar_item_tools(s, part, bar_page)
                                        } else if let item = picked {
                                            let keys = saved_shortcuts(s, selected).map(i -> i.key)
                                            shortcut_tools(
                                                s,
                                                item,
                                                selected,
                                                keys,
                                                compact,
                                                samples,
                                                width,
                                            )
                                        } else if s.editing == "layout" {
                                            workspace_gallery(
                                                viewing,
                                                panel_width: width,
                                                short: page_height < 224.0,
                                            )
                                        } else if s.editing == "windows" {
                                            edit_windows(s, width, compact and page_height < 248.0)
                                        } else if s.editing == "bar" {
                                            if bar_page == 0 {
                                                edit_bar(s, width, page_height, compact)
                                            } else {
                                                bar_parts(s, inspector: true)
                                            }
                                        } else {
                                            if dock_page == 0 {
                                                edge_positions(
                                                    s,
                                                    selected?.edge ?? s.dock_edge,
                                                    width,
                                                    page_height,
                                                    compact,
                                                )
                                                dock_styles(s, selected, width, page_height)
                                            }
                                            if let d = selected {
                                                extra_options(s, d, dock_page, width)
                                            } else {
                                                edit_dock(s, dock_page, width)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // The desktop tabs share one height. Other inspectors reserve
            // space below shorter pages to keep the title from moving.
            if not desktop and room > page_height {
                stack(height: (room - page_height) * 1dp) {
                }
            }
            if shift > 0.0 and spacer_edge == .bottom {
                stack(height: shift * 1dp) {
                }
            }
        }
    }
}

/// The desktop keeps each window at its actual size, including the application's
/// own header. The frame decoration selects its inspector instead of moving it.
view editor_windows(a: Layout) {
    let front = front_place(a)
    ui.Map(name: "Desktop", contain_pins: true, fill) {
        for focused in [false, true] {
            for s in strips_here(a).filter(h -> h.placed and not h.leaving) {
                for p in places_of(a, s.key) {
                    if (front == p.key) == focused and not is_minimized(p) and not p.leaving {
                        ui.MapPin(
                            name: p.key,
                            item: p.key,
                            x: pin_x(a, s, p),
                            y: s.canvas_y,
                            width: if s.canvas_width > 0 { s.canvas_width } else { 720 },
                            height: if s.canvas_height > 0 { s.canvas_height } else { 480 },
                        ) {
                            frame_classic(
                                a,
                                p,
                                focused,
                                bar_lists_actions_for(shell, true, true),
                                true,
                            )
                        }
                    }
                }
            }
        }
    }
}
