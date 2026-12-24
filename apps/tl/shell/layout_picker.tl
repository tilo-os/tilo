/// Layouts: the presets a person picks among, each a named set of the settings `chrome.tl`
/// holds, and the individual settings underneath for anyone who wants to tune one thing.
/// Picking a preset applies it live through the shared motion primitives; changing one
/// setting after that makes the result "Custom, based on X" and never loses the preset.
///
/// Each preset's card draws the shell **with the real views**: the bar's parts and the dock's
/// items in miniature, on the edge and in the fit and material the preset names, so what a
/// person picks is what they get.
/// The layout picker: a card per preset, the one in use marked, and the sentence saying where
/// the settings stand.
view layouts(s: Shell) {
    stack(gap: .section) {
        workspace_gallery(viewing)
        window_button_picker(s, false)
        section("Bars and docks") {
            if s.tuned {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Text(access(s), role: .label)
                    spacer
                    button(reset(s))
                }
            }
            // Applying a preset inserts a missing launcher first. Keep a moved
            // launcher in place and show the same shortcuts across all cards.
            let saved = saved_shortcuts(s, .none)
            let add_launcher = not saved.any(i -> i.key == "launcher")
            let items = saved.take(if add_launcher { 4 } else { 5 })
            grid(min: 15rem, gap: .section) {
                for preset in cases(ChromePreset) {
                    layout_card(s, preset, items, add_launcher)
                }
            }
        }
    }
}

view workspace_gallery(v: Viewing, panel_width: Float = 0.0, short: Bool = false) {
    stack(gap: .related) {
        if panel_width == 0.0 {
            row(align: .center, gap: .related, wrap: true) {
                ui.Text("Desktop layout", role: .heading)
                spacer
                ui.Button("Edit desktop", icon: .sliders_horizontal, role: .plain) {
                    on press: edit_desktop(shell, "layout")
                }
            }
        }
        if panel_width > 0.0 {
            // Keep all four choices together in the inspector. Let large text
            // and side docks collapse the grid before labels get cut off.
            grid(columns: if panel_width >= 17.0 * space.rem { 2 } else { 1 }, gap: .sibling) {
                for key in workspace_views() {
                    workspace_choice(v, key, panel_width, short)
                }
            }
        } else {
            grid(min: 16rem, gap: .sibling) {
                for key in workspace_views() {
                    workspace_choice(v, key, 0.0, false)
                }
            }
        }
        ui.Text("Your apps stay open when you switch.", role: .caption, secondary: true)
        if styles.installed.offered.any(
            style -> style_listed(style) and not built_in_view(style.style),
        ) {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Other layouts", role: .caption, secondary: true)
                installed_styles(v)
            }
        }
    }
}

// Reuse the same sheet of text in each arrangement so it is the placement,
// tabs and desktop controls that change when comparing layouts.
fn miniature(x: Float, y: Float, w: Float, h: Float, ink: ui.Ink) -> ui.Shape {
    ui.Shape.rect(x: x, y: y, w: w, h: h, round: 0.22, fill: .some(ink))
}

fn preview_sheet(x: Float, y: Float, w: Float, h: Float, front: Bool) -> List<ui.Shape> {
    [
        ui.Shape.rect(
            x: x,
            y: y,
            w: w,
            h: h,
            round: 0.07,
            fill: .some(.surface),
            stroke: .some(.track),
            weight: .hairline,
        ),
        miniature(
            x + w * 0.11,
            y + h * 0.27,
            w * 0.49,
            h * 0.09,
            if front { .accent } else { .muted },
        ),
        miniature(x + w * 0.11, y + h * 0.48, w * 0.77, h * 0.06, .track),
        miniature(x + w * 0.11, y + h * 0.63, w * 0.63, h * 0.06, .track),
        miniature(x + w * 0.11, y + h * 0.78, w * 0.71, h * 0.06, .track),
    ]
}

// The focused shortcut grows most, with a smaller lift on either side.
fn preview_rise(slot: Int, centre: Int, zoom: Float) -> Float {
    if slot == centre {
        zoom
    } else if slot == centre - 1 or slot == centre + 1 { zoom * 0.5 } else { 0.0 }
}

fn miniature_shortcut(slot: Int, mac: Bool, floating: Bool, chosen: Bool) -> ui.Shape {
    let zoom = if mac and chosen { preset_dock_zoom(shell, .macos) } else { 0.0 }
    let rise = preview_rise(slot, 2, zoom)
    let x = 0.5 + (slot - 2).to_float() * if mac { 0.081 } else { 0.075 }
    let w = 0.05 * (1.0 + rise)
    let h = 0.09 * (1.0 + rise)
    miniature(
        x - w * 0.5,
        if floating { 0.94 } else { 0.955 } - h,
        w,
        h,
        if slot == 0 {
            .accent
        } else if slot == 1 { .warning } else if slot == 3 { .success } else { .info },
    )
}

fn workspace_scene(key: Text, chosen: Bool) -> List<ui.Shape> {
    let base = [ui.Shape.rect(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.1, fill: .some(.track))]
    let lift = if chosen { 0.04 } else { 0.0 }
    if key == "strips" {
        return base
            + preview_sheet(0.04, 0.1, 0.22, 0.8, false)
            + preview_sheet(0.29, 0.1 - lift, 0.42, 0.8, true)
            + preview_sheet(0.74, 0.1, 0.22, 0.8, false)
            + [
                miniature(0.32, 0.15 - lift, 0.16, 0.08, .accent),
                miniature(0.5, 0.15 - lift, 0.16, 0.08, .track),
            ]
    }
    if key == "canvas" {
        let y = 0.31 - lift
        return base
            + [
                miniature(0.06, 0.09, 0.38, 0.56, .surface),
                miniature(0.1, 0.16, 0.2, 0.05, .muted),
                miniature(0.1, 0.28, 0.29, 0.05, .track),
                miniature(0.08, 0.38, 0.34, 0.11, .accent),
                miniature(0.1, 0.54, 0.23, 0.05, .track),
                ui.Shape.line(x1: 0.42, y1: 0.435, x2: 0.55, y2: y + 0.14, stroke: .accent),
                miniature(0.54, y, 0.41, 0.58, .surface),
                miniature(0.57, y + 0.05, 0.35, 0.34, .info),
                ui.Shape.ellipse(
                    cx: 0.66,
                    cy: y + 0.16,
                    rx: 0.045,
                    ry: 0.073,
                    fill: .some(.surface),
                ),
                miniature(0.57, y + 0.45, 0.2, 0.05, .muted),
                miniature(0.15, 0.73, 0.29, 0.17, .surface),
                miniature(0.19, 0.79, 0.15, 0.04, .track),
            ]
    }
    let mac = key == "macos"
    let tilo = key == "tilo"
    let x = if mac { 0.12 } else { 0.34 }
    let y = if mac { 0.22 - lift } else { 0.26 - lift }
    let windows = preview_sheet(
        if mac { 0.47 } else { 0.08 },
        if mac { 0.32 } else if tilo { 0.15 } else { 0.09 },
        0.44,
        0.45,
        false,
    )
        + preview_sheet(x, y, 0.53, 0.52, true)
    let controls = if mac {
        [
            miniature(0.0, 0.0, 1.0, 0.1, .surface),
            miniature(0.06, 0.035, 0.2, 0.03, .muted),
            miniature(0.82, 0.035, 0.11, 0.03, .muted),
            miniature(x + 0.035, y + 0.045, 0.026, 0.05, .danger),
            miniature(x + 0.075, y + 0.045, 0.026, 0.05, .warning),
            miniature(x + 0.115, y + 0.045, 0.026, 0.05, .success),
            miniature(0.29, 0.82, 0.42, 0.15, .surface),
        ]
    } else if tilo {
        [
            miniature(0.0, 0.0, 1.0, 0.12, .surface),
            miniature(0.06, 0.04, 0.06, 0.04, .accent),
            miniature(0.82, 0.04, 0.11, 0.04, .muted),
            miniature(x + 0.38, y + 0.045, 0.11, 0.04, .muted),
            miniature(0.29, 0.82, 0.42, 0.15, .surface),
        ]
    } else {
        [
            miniature(x + 0.42, y + 0.045, 0.07, 0.04, .muted),
            miniature(0.0, 0.82, 1.0, 0.18, .surface),
            miniature(0.84, 0.89, 0.1, 0.04, .muted),
        ]
    }
    base
        + windows
        + controls
        + [0, 1, 2, 3, 4].map(i -> miniature_shortcut(i, mac, mac or tilo, chosen))
}

view workspace_choice(v: Viewing, key: Text, panel_width: Float, short: Bool) {
    let chosen = matches_view(key)
    let name = workspace_view_name(key)
    let description = if key == "canvas" {
        "Arrange files, previews and notes freely."
    } else if key == "strips" {
        "Scroll through columns of tabbed windows."
    } else if key == "macos" {
        "App menus above and a magnifying dock below."
    } else { "Switch windows from the taskbar." }
    ui.Card(accessible_name: name, selected: chosen, preview: true, compact: short) {
        on activate: use_workspace_view(v, key)
        body: {
            if panel_width > 0.0 {
                let wide = not short and panel_width >= 340.0
                stack(gap: if wide { .related } else { .tight }, align: .center) {
                    ui.Drawing(
                        workspace_scene(key, chosen),
                        meaning: .decoration,
                        motion: .brisk,
                        width: .some(if wide { 112.0 } else { 78.0 }),
                        height: .some(if wide { 69.0 } else { 48.0 }),
                    )
                    row(align: .center, distribute: .center, gap: .tight) {
                        ui.Text(name, role: .label)
                        if chosen {
                            ui.Icon(.circle_check, accent: true, size: .small)
                        }
                    }
                }
            } else {
                row(align: .center, gap: .related) {
                    ui.Drawing(
                        workspace_scene(key, chosen),
                        meaning: .decoration,
                        motion: .brisk,
                        width: .some(94.0),
                        height: .some(58.0),
                    )
                    stack(gap: .tight, fill) {
                        row(gap: .tight, align: .center) {
                            ui.Text(name, role: .label, fill)
                            if chosen {
                                ui.Icon(.circle_check, accent: true, size: .small)
                            }
                        }
                        ui.Text(description, role: .caption, secondary: true)
                    }
                }
            }
        }
    }
}

/// What the person's settings stand as: the preset's name, or "Custom, based on" it.
fn access(s: Shell) -> Text {
    if s.tuned {
        if s.based_on == .tilo {
            "Custom, based on Tilo"
        } else if s.based_on == .macos {
            "Custom, based on macOS"
        } else if s.based_on == .windows {
            "Custom, based on Windows"
        } else if s.based_on == .gnome {
            "Custom, based on GNOME"
        } else if s.based_on == .windows_desktop {
            "Custom, based on the traditional desktop"
        } else { "Custom, based on Minimal" }
    } else { preset_title(s.preset) }
}

/// Short, crisp display name for each layout preset card.
fn preset_title(preset: ChromePreset) -> Text {
    if preset == .tilo {
        "Tilo"
    } else if preset == .macos {
        "Like macOS"
    } else if preset == .windows {
        "Like Windows"
    } else if preset == .gnome {
        "Like GNOME"
    } else if preset == .windows_desktop { "Traditional desktop" } else { "Minimal" }
}

/// One preset's card: its name, what it is, and a miniature of the shell it makes, drawn
/// from the preset's own settings rather than pictured.
view layout_card(s: Shell, preset: ChromePreset, items: List<DockItem>, add_launcher: Bool) {
    let chosen = s.preset == preset and not s.tuned
    ui.Card(accessible_name: preset_title(preset), selected: chosen, preview: true) {
        body: {
            row(align: .center, gap: .tight) {
                ui.Text(preset_title(preset), role: .label, fill)
                if chosen {
                    ui.Icon(.circle_check, accent: true, size: .small)
                }
            }
            preview(preset, chosen, items, add_launcher, preset_dock_zoom(s, preset))
            ui.Text(describe(preset), role: .caption, secondary: true)
        }
        on activate: apply(s, preset)
    }
}

/// What a preset is, in a sentence.
fn describe(preset: ChromePreset) -> Text {
    if preset == .tilo {
        "Top bar and a floating dock."
    } else if preset == .macos {
        "App menus and a magnifying dock."
    } else if preset == .windows {
        "Centered apps in a single taskbar."
    } else if preset == .gnome {
        "Top bar with an overview."
    } else if preset == .windows_desktop {
        "App menus and a smaller dock."
    } else { "Reveal the bar and dock at the edges." }
}

/// A preset's shell in miniature: where its bar and dock stand, how they sit, and what they hold,
/// drawn with the same views and materials the shell itself uses at the size a card gives them.
view preview(
    preset: ChromePreset,
    chosen: Bool,
    items: List<DockItem>,
    add_launcher: Bool,
    zoom: Float,
) {
    let has_bar = preset == .tilo
        or preset == .macos
        or preset == .gnome
        or preset == .windows_desktop
    let has_dock = preset == .tilo
        or preset == .macos
        or preset == .windows
        or preset == .windows_desktop
    stack(gap: .tight, height: 11.5rem) {
        if preset == .minimal {
            row(align: .center, distribute: .center, padding: .tight) {
                ui.Badge("Top edge", tone: .neutral)
            }
        } else if has_bar {
            ui.Chrome(
                shape: .square,
                material: if preset == .macos or preset == .windows_desktop {
                    .glass
                } else { .calm },
            ) {
                row(align: .center, padding: .tight) {
                    preview_bar(preset)
                }
            }
        }
        // Keep the same windows between the real bar and dock so their
        // placement stays easy to compare across presets.
        let lift = if chosen { 0.08 } else { 0.0 }
        row(align: .center, distribute: .center, fill) {
            ui.Drawing(
                preview_sheet(0.33, 0.04, 0.52, 0.74, false)
                    + preview_sheet(0.12, 0.2 - lift, 0.52, 0.74, true),
                meaning: .decoration,
                motion: .brisk,
                width: .some(132.0),
                height: .some(44.0),
            )
        }
        if preset == .minimal {
            row(align: .center, distribute: .center, padding: .tight) {
                ui.Badge("Bottom edge", tone: .neutral)
            }
        } else if has_dock {
            row(align: .center, distribute: .center) {
                ui.Chrome(
                    shape: if preset == .windows { .square } else { .rounded },
                    fill: if preset == .windows { 1 } else { 0 },
                    material: if preset == .windows { .calm } else { .glass },
                ) {
                    preview_dock(preset, items, add_launcher, zoom)
                }
            }
        }
    }
}

view preview_clock() {
    ui.Text(device.time.clock, role: .caption, numeric: true, lines: 1, truncate)
}

/// The miniature bar: its parts, left to right, in the fit the preset gives it.
view preview_bar(preset: ChromePreset) {
    row(gap: .tight, align: .center, fill) {
        ui.Icon(.tilo, size: .small)
        if preset == .macos or preset == .windows_desktop {
            ui.Text("File", role: .caption)
            ui.Text("Edit", role: .caption)
            if not space.compact {
                ui.Text("View", role: .caption)
            }
        }
        spacer
        preview_clock()
        if preset != .macos and preset != .windows_desktop {
            spacer
        }
        ui.Icon(.bell, size: .small)
    }
}

/// The same app marks as the dock, without live buttons inside a selectable card.
view preview_dock(preset: ChromePreset, items: List<DockItem>, add_launcher: Bool, zoom: Float) {
    let scale = preset_dock_scale(preset) / preset_dock_scale(.tilo)
    let count = items.len() + if add_launcher { 1 } else { 0 }
    let centre = if count >= 4 { 2 } else if count > 1 { 1 } else { 0 }
    row(
        gap: .tight,
        align: if zoom > 0.0 { .end } else { .center },
        distribute: .center,
        fill: if preset == .windows { 1 } else { 0 },
    ) {
        if preset == .windows {
            spacer
        }
        // Freeze the wave over the middle shortcut. Magnify sizes the artwork
        // without putting extra buttons or pointer targets inside the card.
        for slot in [0, 1, 2, 3, 4] {
            if slot < count {
                let rise = preview_rise(slot, centre, zoom)
                ui.Magnify(scale: scale * (1.0 + rise), zoom: 0.0) {
                    if add_launcher and slot == 0 {
                        ui.Icon(.layout_grid, size: .regular, tile: true)
                    } else if let item = items.at(if add_launcher { slot - 1 } else { slot }) {
                        ui.Icon(
                            if item.icon == "" { .app_window } else { item.icon },
                            size: .regular,
                            tile: true,
                        )
                    }
                }
            }
        }
        if preset == .windows {
            // Balance the leading spacer so the clock cannot push the run to the left.
            row(fill, distribute: .end, gap: .none) {
                preview_clock()
            }
        }
    }
}

/// The settings underneath the presets: the bar's and the dock's, each change one action.
view shell_settings(s: Shell) {
    std.page(s) {
        stack(gap: .section) {
            layouts(s)
            section(bar_name(s.bar_edge)) {
                form {
                    ui.Toggle(shown: s.bar_shown, label: bar_visibility_label(s.bar_edge)) {
                        on check(on): show_bar(s, on)
                    }
                    ui.ToggleGroup(caption: "Edge", fill: true) {
                        for edge in [Edge.top, Edge.bottom] {
                            ui.Segment(edge.label(), chosen: s.bar_edge == edge) {
                                on press: bar_on(s, edge)
                            }
                        }
                    }
                    ui.ToggleGroup(caption: "Fit", fill: true) {
                        for fit in cases(Fit) {
                            ui.Segment(fit.label(), chosen: s.bar_fit == fit) {
                                on press: set_bar_fit(s, fit)
                            }
                        }
                    }
                    ui.ToggleGroup(caption: "Material", fill: true) {
                        for finish in cases(Finish) {
                            ui.Segment(finish.label(), chosen: s.bar_finish == finish) {
                                on press: set_bar_finish(s, finish)
                            }
                        }
                    }
                    showing_options(s, bar: true)
                    ui.ToggleGroup(caption: "Size", fill: true) {
                        for size in cases(Size) {
                            ui.Segment(size.label(), chosen: s.bar_size == size) {
                                on press: set_bar_size(s, size)
                            }
                        }
                    }
                }
                bar_parts(s)
            }
            section("Dock") {
                form {
                    ui.Toggle(shown: s.dock_shown, label: "Show the dock") {
                        on check(on): show_dock(s, on)
                    }
                    ui.ToggleGroup(caption: "Edge", fill: true) {
                        for edge in cases(Edge) {
                            ui.Segment(edge.label(), chosen: s.dock_edge == edge) {
                                on press: dock_on(s, edge)
                            }
                        }
                    }
                    ui.ToggleGroup(caption: "Fit", fill: true) {
                        for fit in cases(Fit) {
                            ui.Segment(fit.label(), chosen: s.dock_fit == fit) {
                                on press: set_dock_fit(s, fit)
                            }
                        }
                    }
                    ui.ToggleGroup(caption: "Material", fill: true) {
                        for finish in cases(Finish) {
                            ui.Segment(finish.label(), chosen: s.dock_finish == finish) {
                                on press: set_dock_finish(s, finish)
                            }
                        }
                    }
                    showing_options(s)
                    dock_size_options(s)
                }
                dock_settings(s)
            }
        }
    }
}

/// The live inspector and the layout picker change the same visibility policy.
view showing_options(s: Shell, bar: Bool = false) {
    let current = if bar { s.bar_showing } else { s.dock_showing }
    row(gap: .tight, align: .center, distribute: .between, wrap: true) {
        ui.Text("When it shows", role: .label)
        ui.MenuButton(current.label()) {
            for showing in cases(Showing) {
                ui.MenuItem(showing.label(), checked: current == showing) {
                    on choose: if bar {
                        set_bar_showing(s, showing)
                    } else { set_dock_showing(s, showing) }
                }
            }
        }
    }
}

view dock_size_options(s: Shell, extra: Option<ExtraDock> = .none, caption: Option<Text> = .none) {
    // Compact always uses small buttons. Keep the chosen size for the
    // other styles and leave the scale slider available in every style.
    if (extra?.look ?? s.dock_look) != .compact {
        ui.ToggleGroup(caption: caption ?? std.say("Size"), fill: true) {
            for size in cases(Size) {
                ui.Segment(size.label(), chosen: (extra?.size ?? s.dock_size) == size) {
                    on press: if let d = extra {
                        size_shortcuts(d, size)
                    } else { set_dock_size(s, size) }
                }
            }
        }
    }
}

/// The bar's parts, in the person's order, each shown or hidden, drag-reorderable in place.
view bar_parts(s: Shell, inspector: Bool = false) {
    let title = std.say("Parts, in order")
    stack(gap: .related) {
        if not inspector {
            ui.Text(title, role: .heading)
        }
        ui.DragRun(
            name: title,
            axis: .vertical,
            align: .stretch,
            gap: if inspector and not space.compact { .tight } else { .related },
        ) {
            on drop(moved: BarPart, at: Int): place_part(s, moved, at)
            for part in s.bar_parts {
                ui.DragItem(part, title: part_name(part.kind)) {
                    part_row(s, part)
                }
            }
        }
        // Once added, app menus use the same visibility control as
        // every other part so restoring them preserves their position.
        if not s.bar_parts.any(p -> p.kind == BarPartKind.app_menu) {
            button(show_app_menus(s))
        }
    }
}

/// The drag handle moves the part. Its named switch controls visibility.
view part_row(s: Shell, part: BarPart) {
    row(align: .center, gap: .related) {
        ui.Icon(part.kind.icon(), secondary: true)
        ui.Toggle(shown: part.shown, label: part_name(part.kind), fill) {
            on check(on): show_part(s, part, on)
        }
    }
}

/// The dock's settings and pinned items (drag-reorderable, unpinnable).
view dock_settings(s: Shell) {
    stack(gap: .section) {
        form {
            dock_behavior(s, 0.0)
        }
        dock_contents(s)
    }
}

view dock_behavior(s: Shell, width: Float) {
    if s.dock_fit == .floating {
        ui.Toggle(shown: s.dock_auto_fit, label: "Fit icons to the screen") {
            on check(on): fit_dock_icons(s, on)
        }
    }
    ui.Toggle(shown: s.dock_zoom, label: "Magnify the item under the pointer") {
        on check(on): set_dock_zoom(s, on)
    }
    if s.dock_zoom {
        if width > 0.0 {
            magnification_sample(s, .none, width)
        } else {
            ui.Text("Magnification", role: .label)
        }
        ui.Slider(
            bind: s.dock_zoom_amount,
            label: "Magnification",
            min: 0.1,
            max: 1.5,
            step: 0.05,
            percentage: true,
            shows_value: true,
        )
    }
}

view dock_contents(s: Shell) {
    stack(gap: .related) {
        stack(gap: .tight) {
            ui.Toggle(shown: s.dock_running, label: "Running apps") {
                on check(on): set_dock_running(s, on)
            }
            ui.Toggle(shown: s.dock_launcher, label: "Launcher entry") {
                on check(on): set_dock_launcher(s, on)
            }
            if taskbar_status_available(s) {
                ui.Toggle(shown: s.dock_status, label: "Device controls") {
                    on check(on): set_dock_status(s, on)
                }
            }
        }
        section("Pinned items") {
            ui.DragRun(axis: .vertical, align: .stretch) {
                on drop(moved: DockItem, at: Int): place_item(s, moved, at)
                for item in saved_shortcuts(s, .none) {
                    shortcut_row(s, item, .none)
                }
            }
        }
    }
}

/// Compare the same controls in Settings and in the live inspector.
/// These marks are inert. Pressing anywhere on a card chooses its style.
view window_button_picker(s: Shell, strip: Bool) {
    let compact = s.editing == "windows"
    stack(gap: .tight) {
        // In a short inspector, share the caption and give every sample
        // a full touch target. Its accessible name stays on the card.
        row(align: .center, distribute: .between) {
            ui.Text(
                "Window buttons",
                role: if strip { .caption } else { .subheading },
                secondary: strip,
            )
            if strip {
                ui.Text(s.window_buttons.label(), role: .caption)
            }
        }
        // Four choices fit as two pairs in the inspector. A third column
        // would leave Frameless by itself on the last line.
        grid(
            min: if strip { 49dp } else { 8.0 * space.rem * 1dp },
            gap: if strip { .tight } else { .sibling },
        ) {
            for style in cases(WindowButtons) {
                let chosen = s.window_buttons == style
                ui.Card(
                    accessible_name: "Window buttons: {style.label()}",
                    selected: chosen,
                    compact: compact,
                    preview: true,
                ) {
                    on activate: set_window_buttons(s, style)
                    body: {
                        stack(gap: .related) {
                            row(
                                align: .center,
                                distribute: .center,
                                height: if strip { 32dp } else { space.rem * 1dp },
                                gap: if strip { .none } else { .tight },
                            ) {
                                if not strip and style != .macos {
                                    spacer
                                }
                                if style == .macos {
                                    ui.Drawing(
                                        [
                                            ui.Shape.ellipse(
                                                cx: 0.12,
                                                cy: 0.5,
                                                rx: 0.1,
                                                ry: 0.36,
                                                fill: .some(.danger),
                                            ),
                                            ui.Shape.ellipse(
                                                cx: 0.5,
                                                cy: 0.5,
                                                rx: 0.1,
                                                ry: 0.36,
                                                fill: .some(.warning),
                                            ),
                                            ui.Shape.ellipse(
                                                cx: 0.88,
                                                cy: 0.5,
                                                rx: 0.1,
                                                ry: 0.36,
                                                fill: .some(.success),
                                            ),
                                        ],
                                        meaning: .decoration,
                                        width: .some(if strip { 36.0 } else { 50.0 }),
                                        height: .some(if strip { 10.0 } else { 14.0 }),
                                    )
                                    if not strip {
                                        spacer
                                    }
                                } else if style == .frameless {
                                    ui.Icon(.app_window, size: .small)
                                } else {
                                    ui.Icon(.minus, size: .small)
                                    if style == .windows {
                                        ui.Icon(.square, size: .small)
                                    } else {
                                        ui.Icon(.maximize_2, size: .small)
                                    }
                                    ui.Icon(.x, size: .small)
                                }
                            }
                            if not strip {
                                row(align: .center, gap: .tight) {
                                    ui.Text(style.label(), role: .label, fill)
                                    if chosen {
                                        ui.Icon(.circle_check, accent: true, size: .small)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
