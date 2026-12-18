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
        style_switch(viewing)
        ui.ToggleGroup(caption: "Window buttons", fill: true) {
            for style in cases(WindowButtons) {
                ui.Segment(style.label(), chosen: s.window_buttons == style) {
                    on press: set_window_buttons(s, style)
                }
            }
        }
        section("Layouts") {
            row(gap: .related, align: .center) {
                ui.Text(access(s), role: .subheading)
                if s.tuned {
                    spacer
                    button(reset(s))
                }
            }
            grid(min: 15rem, gap: .section) {
                for preset in cases(ChromePreset) {
                    layout_card(s, preset)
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
view layout_card(s: Shell, preset: ChromePreset) {
    let chosen = s.preset == preset and not s.tuned
    ui.Card(accessible_name: preset_title(preset), selected: chosen) {
        body: {
            row(align: .center, gap: .tight) {
                ui.Text(preset_title(preset), role: .label, fill)
                if chosen {
                    ui.Badge("In use", tone: .success)
                }
            }
            preview(preset)
            ui.Text(describe(preset), role: .caption, secondary: true, lines: 2)
        }
        on activate: apply(s, preset)
    }
}

/// What a preset is, in a sentence.
fn describe(preset: ChromePreset) -> Text {
    if preset == .tilo {
        "Top bar and a compact dock with plain icons."
    } else if preset == .macos {
        "App menus above and a magnifying dock below."
    } else if preset == .windows {
        "Centered apps and status in one taskbar."
    } else if preset == .gnome {
        "Top bar with the overview on demand."
    } else if preset == .windows_desktop {
        "Floating windows, app menus and a small dock."
    } else {
        "Move to an edge to reveal the bar or dock."
    }
}

/// A preset's shell in miniature: where its bar and dock stand, how they sit, and what they hold,
/// drawn with the same views and materials the shell itself uses at the size a card gives them.
view preview(preset: ChromePreset) {
    let has_bar = preset == .tilo
        or preset == .macos
        or preset == .gnome
        or preset == .windows_desktop
    let has_dock = preset == .tilo
        or preset == .macos
        or preset == .windows
        or preset == .windows_desktop
    stack(gap: .tight, height: 9.5rem) {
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
        if preset == .windows_desktop {
            row(gap: .tight, align: .center, distribute: .center, fill) {
                ui.Chrome(shape: .rounded, material: .calm) {
                    row(gap: .tight, padding: .tight) {
                        ui.Icon(.app_window, size: .small)
                        ui.Icon(.x, size: .small)
                    }
                }
                ui.Chrome(shape: .rounded, material: .calm) {
                    row(gap: .tight, padding: .tight) {
                        ui.Icon(.file_text, size: .small)
                        ui.Icon(.x, size: .small)
                    }
                }
            }
        } else {
            spacer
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
                    row(align: .center, padding: .tight) {
                        preview_dock(preset)
                    }
                }
            }
        }
    }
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
        ui.Text("4:28", role: .caption, numeric: true)
        spacer
        ui.Icon(.bell, size: .small)
    }
}

/// The same app marks as the dock, without live buttons inside a selectable card.
view preview_dock(preset: ChromePreset) {
    let tiled = preset != .tilo
    row(
        gap: .tight,
        align: .center,
        distribute: .center,
        fill: if preset == .windows { 1 } else { 0 },
    ) {
        ui.Icon(.layout_grid, size: if preset == .macos { .large } else { .regular }, tile: tiled)
        ui.Icon(.notebook, size: if preset == .macos { .large } else { .regular }, tile: tiled)
        ui.Icon(.mail, size: if preset == .macos { .large } else { .regular }, tile: tiled)
        ui.Icon(
            .message_square,
            size: if preset == .macos { .large } else { .regular },
            tile: tiled,
        )
        ui.Icon(.folder, size: if preset == .macos { .large } else { .regular }, tile: tiled)
    }
}

/// The settings underneath the presets: the bar's and the dock's, each change one action.
view shell_settings(s: Shell) {
    std.page(s) {
        stack(gap: .section) {
            layouts(s)
            section("Top bar") {
                form {
                    ui.Toggle(shown: s.bar_shown, label: "Show the top bar") {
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
view bar_parts(s: Shell) {
    section("Parts, in order") {
        ui.DragRun(axis: .vertical, align: .stretch) {
            on drop(moved: BarPart, at: Int): place_part(s, moved, at)
            for part in s.bar_parts {
                ui.DragItem(part, title: part_name(part.kind)) {
                    part_row(s, part)
                }
            }
        }
        row(gap: .related) {
            if s.bar_parts.any(p -> p.kind == BarPartKind.app_menu) {
                button(hide_app_menus(s))
            } else {
                button(show_app_menus(s))
            }
        }
    }
}

/// One bar part in the settings: its glyph, its name, and whether it shows.
view part_row(s: Shell, part: BarPart) {
    ui.ListRow(part_name(part.kind), icon: part.kind.icon(), selected: part.shown) {
        trailing: {
            ui.Button(if part.shown { "Shown" } else { "Hidden" }, toggled: part.shown) {
                on press: show_part(s, part, not part.shown)
            }
        }
    }
}

/// The dock's settings and pinned items (drag-reorderable, unpinnable).
view dock_settings(s: Shell) {
    stack(gap: .section) {
        dock_behavior(s)
        dock_contents(s)
    }
}

view dock_behavior(s: Shell) {
    form {
        if s.dock_fit == .floating {
            ui.Toggle(shown: s.dock_auto_fit, label: "Fit icons to the screen") {
                on check(on): fit_dock_icons(s, on)
            }
        }
        ui.Toggle(shown: s.dock_zoom, label: "Magnify the item under the pointer") {
            on check(on): set_dock_zoom(s, on)
        }
        if s.dock_zoom {
            ui.Text("Magnification", role: .label)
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
        }
        section("Pinned items") {
            ui.DragRun(axis: .vertical, align: .stretch) {
                on drop(moved: DockItem, at: Int): place_item(s, moved, at)
                for item in s.dock_items {
                    shortcut_row(s, item, .none)
                }
            }
        }
    }
}
