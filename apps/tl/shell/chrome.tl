/// The person's shell: which parts the top bar and the dock have, in what order, on which
/// edge, how they look and when they show. It is the person's own document, synced to their
/// devices with history and undo; every change is one of the actions below, so an agent
/// acting for the person changes it exactly as they do, and undo takes any of it back.
///
/// shell.md's model: a shell is a view of the person's layout. This document is the
/// layout's chrome — the bar and the dock — and the rest of the person's layout
/// (windows, strips, canvas places) is the shell's own layout beside it.
/// The edge of the screen a part rides.
enum Edge {
    /// Top
    top (icon: .panel_top)
    /// Bottom
    bottom (icon: .panel_bottom)
    /// Left
    left (icon: .panel_left)
    /// Right
    right (icon: .panel_right)
}

/// The corner of the display the cards of what is live dock in.
enum CardCorner {
    /// Top left
    top_leading
    /// Top right
    top_trailing
    /// Bottom left
    bottom_leading
    /// Bottom right
    bottom_trailing
}

/// How a bar or dock sits in its edge: inset with rounded corners, floating over what it
/// covers, or edge to edge and square.
enum Fit {
    floating
    full
}

/// What a bar or dock is made of: the theme's translucent material over what is behind it,
/// or its opaque bar ground.
enum Finish {
    translucent
    solid
}

/// When a bar or dock shows.
enum Showing {
    /// Always
    always
    /// While no window covers it
    ///
    /// It hides while a window would cover it, and comes back when that window goes.
    no_overlap
    /// At the screen's edge
    ///
    /// Hidden until the pointer bumps the edge it rides.
    edge_reveal
    /// After a moment
    ///
    /// Hidden once the pointer has not been over it for a while.
    auto_hide
}

/// How large the parts are.
enum Size {
    /// Small
    small
    /// Regular
    regular
    /// Large
    large
}

/// How window frame controls look and behave: Tilo's own strip controls, macOS-style buttons,
/// Windows-style minimize/maximize/close, or frameless (controls hidden until hovered/menu).
enum WindowButtons {
    /// Tilo
    tilo
    /// macOS
    macos
    /// Windows
    windows
    /// Frameless
    frameless
}

enum DockLook {
    /// Tiles
    tiles
    /// Plain
    plain
    /// Compact
    compact
}

/// One part a person can put on the top bar, in their order. The case's icon is the glyph the
/// settings and the drag ghost show for it.
enum BarPartKind {
    /// The system's menu: Tilo, and the device's own commands.
    menu (icon: .tilo)
    /// The workspace in front, opening the workspaces to switch between.
    workspace (icon: .layers)
    /// The focused app's menus: what that app can do now, on its resource.
    app_menu (icon: .menu)
    /// The strip in front.
    strip (icon: .columns_2)
    /// The tasks running for the person.
    tasks (icon: .bot)
    /// The time.
    clock (icon: .clock)
    /// Who else is here, the person, and the roster of everyone.
    people (icon: .users)
    /// The device's status (the sound, the connection and the battery) and the notifications.
    status (icon: .bell)
    /// The battery on its own, retired: the status part shows it now.
    power (icon: .battery)
    /// The agent's own indicator: a task working for the person.
    agent (icon: .sparkles)
    /// A flexible gap: the bar's parts before it lead, those after it trail.
    spacer (icon: .minus)
}

/// A named set of the settings, which the person applies in one action: a chrome preset.
/// `Viewing.style` (layout.tl) is the *view* — how the same places are shown — and is
/// a different setting; this one names the bar and the dock.
enum ChromePreset {
    /// The dock on the bottom with the bar on the top: Tilo's own.
    tilo (icon: .layout_grid)
    /// A floating, rounded, translucent dock at the bottom, and a top bar with the focused app's menus after the system's.
    macos (icon: .monitor)
    /// A full-width taskbar at the bottom, always shown.
    windows (icon: .panel_right)
    /// The top bar alone; the overview on demand.
    gnome (icon: .menu)
    /// No chrome at rest; the edges reveal what the person needs.
    minimal (icon: .minus)
    /// The traditional desktop: frames floating over the shell, the focused window's own commands in the top bar, and a floating dock at the foot, the shape macOS and GNOME people know.
    windows_desktop (icon: .app_window)
}

/// The person's own shell document, reached as `shell` (`root shell: Shell`).
type Shell (title: name, untitled: "Desktop") {
    // Keep the resource title independent of the selected inspector and shortcut IDs.
    name: Text = ""
    /// The preset the settings were last made from; `tuned` says whether the person has
    /// changed a setting since.
    preset: ChromePreset = .tilo
    /// The preset the settings were last made from, kept while the person tunes one thing,
    /// so the picker says "Custom, based on …" rather than losing where they started.
    based_on: ChromePreset = .tilo
    /// Whether the person has changed a setting since choosing a preset.
    tuned: Bool = false
    /// The top bar.
    bar_shown: Bool = true
    bar_edge: Edge = .top
    bar_fit: Fit = .full
    bar_finish: Finish = .solid
    bar_showing: Showing = .always
    bar_size: Size = .regular
    bar_parts: Collection<BarPart>
    /// The dock.
    dock_shown: Bool = true
    dock_edge: Edge = .bottom
    dock_fit: Fit = .floating
    dock_finish: Finish = .translucent
    dock_showing: Showing = .always
    dock_size: Size = .large
    dock_items: Collection<DockItem>
    dock_scale: Float = 1.25
    dock_auto_fit: Bool = true
    dock_look: DockLook = .tiles
    docks: Collection<ExtraDock>
    minimized: Collection<MinimizedWindow>
    editing: Text = ""
    editing_shortcut: Text = ""
    choosing_shortcuts: Bool = false
    /// The corner of the display in use the cards of what is live dock in: the person's choice,
    /// on every device they use.
    cards_corner: CardCorner = .bottom_trailing
    /// The dock shows the apps running even when nobody pinned them.
    dock_running: Bool = true
    /// Keep device controls beside the clock when the taskbar replaces the top bar.
    dock_status: Bool = true
    /// The dock has a launcher entry.
    dock_launcher: Bool = true
    /// A click on the dock's icons magnifies the item under the pointer, as macOS's Dock
    /// does.
    dock_zoom: Bool = false
    /// How much larger a dock item is under the pointer, when it magnifies: a little over half
    /// again as large at its middle (`0.6`), falling away to its own size a few items off.
    dock_zoom_amount: Float = 0.6
    /// Whether the chosen style's own settings stand over the shell (`style_settings`), opened
    /// from the bar's style menu: the one place a person changes the style they show without an
    /// agent, as `shell.md` §6 says. It is the person's document, so
    /// it survives a switch and an agent opens and closes it as they do.
    settings_open: Bool = false
    /// Strips: whether a strip of several places shows its tab bar. Off, the strip shows the
    /// place in front alone and the others are reached by the window's own menu.
    strips_tabs: Bool = true
    /// Window decoration button style: independent of spatial style and bar/dock preset so a
    /// person can mix-and-match any window frame style with any layout.
    window_buttons: WindowButtons = .tilo
    /// Frames: whether a place let go on the canvas lands on the style's grid, so frames line
    /// up as they are placed. Off, a place stays exactly where it was let go.
    frames_snap: Bool = true
    /// The canvas: whether the person has asked on it yet. Until they have, the empty canvas
    /// says once, quietly, what it is for ("Click anywhere and say what you want"); the first
    /// ask puts that away for good, on every device the person uses.
    canvas_asked: Bool = false
    /// Whether the report picker stands over the windows: the person is choosing the window a
    /// report about a problem is about (`feedback.tl`).
    reporting: Bool = false
    /// The windows the report being made is about, in the order they were picked: the shell's own
    /// record of what the person pointed at, so a report is about something they can read back.
    report_picks: List<ReportPick>
    /// The outline of the rectangle the person dragged over the picker, as `x, y, width, height`
    /// in canvas pixels: empty while no drag stands.
    report_area: List<Int>
}

/// One part of the top bar, in the person's order.
type BarPart {
    /// What the part is; the bar draws it from this, so a part moved is a part the same, and its
    /// name is the one that part goes by.
    kind: BarPartKind = .menu
    /// Whether it shows on the bar; a part off keeps its place in the document.
    shown: Bool = true
}

/// What a part of the bar is called, on the bar and in the settings, from what it is: this
/// package's words, so a shell shows them in the person's language.
fn part_name(kind: BarPartKind) -> Text {
    if kind == .menu {
        std.say("Tilo")
    } else if kind == .workspace {
        std.say("Workspace")
    } else if kind == .app_menu {
        std.say("App menus")
    } else if kind == .strip {
        std.say("Strip")
    } else if kind == .tasks {
        std.say("Tasks")
    } else if kind == .clock {
        std.say("Clock")
    } else if kind == .people {
        std.say("People")
    } else if kind == .status {
        std.say("Status")
    } else if kind == .power {
        std.say("Battery")
    } else if kind == .agent { std.say("Agents") } else { std.say("Gap") }
}

enum DockBadge {
    /// Count
    number
    /// Dot
    dot
    /// Off
    off
}

/// One thing on the dock: a pinned app or resource, the launcher, or an app running now.
type DockItem {
    /// What the item stands for: an app id, or a resource's reference as text.
    key: Text
    /// Its name on the dock, and what assistive technology reads: the app's or the resource's own,
    /// and empty for the launcher, which the dock names from this package's words.
    title: Text = ""
    /// The glyph it shows, by its icon's name.
    icon: Text
    /// Whether the person pinned it; a running app that is not pinned is there while it runs.
    pinned: Bool = true
    /// Whether it runs now.
    running: Bool = false
    /// How many things it has new, as its badge shows.
    badge: Int = 0
    badge_style: DockBadge = .number
    /// Whether it wants the person: a pulsing badge, and an attention mark.
    attention: Bool = false
}

root shell: Shell

/// What a new shell starts with: the bar's parts and the dock's, in the order the default shell
/// shows them. The person arranges them from then on.
initial action seed(s: Shell) {
    s.bar_parts.insert(BarPart(kind: .menu))
    s.bar_parts.insert(BarPart(kind: .workspace))
    s.bar_parts.insert(BarPart(kind: .strip))
    s.bar_parts.insert(BarPart(kind: .agent, shown: false))
    s.bar_parts.insert(BarPart(kind: .spacer))
    s.bar_parts.insert(BarPart(kind: .clock))
    s.bar_parts.insert(BarPart(kind: .spacer))
    s.bar_parts.insert(BarPart(kind: .people))
    s.bar_parts.insert(BarPart(kind: .status))
    if s.dock_launcher {
        s.dock_items.insert(DockItem(key: "launcher", icon: "layout-grid"))
    }
}

/// A shell that kept the retired `power` part beside the status loses it.
migration action drop_the_power_part(s: Shell) {
    s.bar_parts.remove_where(p -> p.kind == BarPartKind.power)
}

/// A shell that kept the retired `tasks` part loses it: what an agent does is the turn of a
/// conversation, which Chat shows, so the bar has no running-tasks cluster.
migration action drop_the_tasks_part(s: Shell) {
    s.bar_parts.remove_where(p -> p.kind == BarPartKind.tasks)
}

/// Keep the desktop bar's original spacing. Earlier versions showed only the first enabled gap.
migration action preserve_bar_spacing(s: Shell) {
    if bar_is_traditional(s) {
        let gaps = s.bar_parts.filter(p -> p.kind == .spacer and p.shown)
        if let second = gaps.at(1) {
            second.shown = false
        }
    }
}

/// Give pinned Notes shortcuts the new notebook icon if they still use the old default.
migration action notes_notebook(s: Shell) {
    for item in s.dock_items {
        if item.key == "so.tilo.notes" and item.icon == "file-text" {
            item.icon = "notebook"
        }
    }
    for dock in s.docks {
        for item in dock.items {
            if item.key == "so.tilo.notes" and item.icon == "file-text" {
                item.icon = "notebook"
            }
        }
    }
}

/// Update the old package and desktop defaults once, leaving custom artwork
/// and the person's order alone, including on additional docks.
migration action distinct_dock_icons(s: Shell) {
    for item in saved_shortcuts(s, .none) + s.docks.flat_map(d -> saved_shortcuts(s, .some(d))) {
        if item.key == "so.tilo.activity" and item.icon == "clock" {
            item.icon = "history"
        }
        if item.key == "so.tilo.api-tester" and item.icon == "globe" {
            item.icon = "send"
        }
        if item.key == "so.tilo.canvas" and item.icon == "image" {
            item.icon = "pen-tool"
        }
        if item.key == "so.tilo.captures" and item.icon == "camera" {
            item.icon = "scan-line"
        }
        if item.key == "so.tilo.chat" and item.icon == "message-circle" {
            item.icon = "message-square"
        }
        if item.key == "so.tilo.disk-usage" and item.icon == "hard-drive" {
            item.icon = "chart-pie"
        }
        if item.key == "so.tilo.ebook" and item.icon == "file-text" {
            item.icon = "book-open"
        }
        if item.key == "so.tilo.hex-editor" and item.icon == "file-code" {
            item.icon = "file-search"
        }
        if item.key == "so.tilo.logs" and item.icon == "file-text" {
            item.icon = "list"
        }
        if item.key == "so.tilo.scratchpad" and item.icon == "file-text" {
            item.icon = "sticky-note"
        }
        if item.key == "so.tilo.tube" and item.icon == "film" {
            item.icon = "circle-play"
        }
        if item.key == "so.tilo.video" and item.icon == "film" {
            item.icon = "list-video"
        }
        if item.key == "so.tilo.activity" and item.icon == "activity" {
            item.icon = "history"
        }
        if item.key == "so.tilo.canvas" and item.icon == "app-window" {
            item.icon = "pen-tool"
        }
        if item.key == "so.tilo.ebook" and item.icon == "file" {
            item.icon = "book-open"
        }
        if item.key == "so.tilo.messages" and item.icon == "message-square" {
            item.icon = "message-circle"
        }
        if item.key == "so.tilo.snippets" and item.icon == "code" {
            item.icon = "square-pen"
        }
        if item.key == "so.tilo.code-editor" and item.icon == "code" {
            item.icon = "file-code"
        }
    }
}

/// Replace shared default icons on pinned apps in every dock. Keep custom artwork and order.
migration action distinguish_pinned_apps(s: Shell) {
    for item in saved_shortcuts(s, .none) + s.docks.flat_map(d -> saved_shortcuts(s, .some(d))) {
        if item.key == "so.tilo.lang.board" and item.icon == "layout-grid" {
            item.icon = "kanban"
        }
        if item.key == "so.tilo.lang.gallery" and item.icon == "layout-grid" {
            item.icon = "layout-dashboard"
        }
        if item.key == "so.tilo.lang.discussion" and item.icon == "message-square" {
            item.icon = "messages-square"
        }
        if item.key == "so.tilo.lang.counter" and item.icon == "hash" {
            item.icon = "list-ordered"
        }
        if item.key == "so.tilo.typst-editor" and item.icon == "code" {
            item.icon = "text-cursor"
        }
    }
}

/// Update Shell shortcuts that still use the monitor shared with Slides. Keep custom icons.
migration action shell_dock_icon(s: Shell) {
    for item in saved_shortcuts(s, .none) + s.docks.flat_map(d -> saved_shortcuts(s, .some(d))) {
        if item.key == "so.tilo.shell" and item.icon == "monitor" {
            item.icon = "panel-top"
        }
    }
}

fn preset_dock_scale(layout: ChromePreset) -> Float {
    if layout == .macos {
        1.45
    } else if layout == .windows {
        1.15
    } else if layout == .tilo or layout == .windows_desktop { 1.25 } else { 1.0 }
}

// The smaller desktop keeps the person's last magnification setting.
fn preset_dock_zoom(s: Shell, layout: ChromePreset) -> Float {
    if layout == .macos {
        0.65
    } else if layout == .windows_desktop { s.dock_zoom_amount } else { 0.0 }
}

/// Uses the preset `layout`: every setting it names at once. The result is exactly that preset,
/// so the picker shows it chosen and "custom" is off.
action apply(s: Shell, layout: ChromePreset) (icon: .layout_grid, label: "Use this layout") {
    if let other = s.docks.find(d -> d.edge == .bottom) {
        other.edge = s.dock_edge
    }
    // The desktop leads with the focused app. Its optional workspace and
    // strip controls remain available in the same editor as every other part.
    let desktop = layout == .macos or layout == .windows_desktop
    if desktop or bar_is_traditional(s) {
        // A desktop starts with the clock in the trailing group. Turning
        // on the second gap lets the clock sit between two flexible spaces.
        let gaps = s.bar_parts.filter(p -> p.kind == .spacer)
        if let first = gaps.first() {
            first.shown = true
        }
        if let second = gaps.at(1) {
            second.shown = not desktop
        }
        if let workspace = s.bar_parts.find(p -> p.kind == .workspace) {
            workspace.shown = not desktop
        }
        if let strip = s.bar_parts.find(p -> p.kind == .strip) {
            strip.shown = not desktop
        }
    }
    s.preset = layout
    s.based_on = layout
    s.tuned = false
    s.dock_auto_fit = true
    s.dock_status = true
    s.dock_scale = preset_dock_scale(layout)
    s.dock_look = .tiles
    if layout != .macos and layout != .windows_desktop {
        s.bar_parts.remove_where(p -> p.kind == BarPartKind.app_menu)
    }
    if layout == .tilo {
        s.bar_shown = true
        s.bar_edge = .top
        s.bar_fit = .full
        s.bar_finish = .solid
        s.bar_showing = .always
        s.bar_size = .regular
        s.dock_shown = true
        s.dock_edge = .bottom
        s.dock_fit = .floating
        s.dock_finish = .translucent
        s.dock_showing = .always
        s.dock_size = .large
        s.dock_running = true
        s.dock_launcher = true
        s.dock_zoom = false
        s.window_buttons = .tilo
    } else if layout == .macos {
        s.bar_shown = true
        s.bar_edge = .top
        s.bar_fit = .full
        s.bar_finish = .translucent
        s.bar_showing = .always
        s.bar_size = .small
        s.dock_shown = true
        s.dock_edge = .bottom
        s.dock_fit = .floating
        s.dock_finish = .translucent
        s.dock_showing = .always
        s.dock_size = .large
        s.dock_running = true
        s.dock_launcher = true
        s.dock_zoom = true
        s.dock_zoom_amount = preset_dock_zoom(s, layout)
        s.window_buttons = .macos
    } else if layout == .windows {
        s.bar_shown = false
        s.dock_shown = true
        s.dock_edge = .bottom
        s.dock_fit = .full
        s.dock_finish = .translucent
        s.dock_showing = .always
        s.dock_size = .large
        s.dock_running = true
        s.dock_launcher = true
        s.dock_zoom = false
        s.window_buttons = .windows
    } else if layout == .windows_desktop {
        s.bar_shown = true
        s.bar_edge = .top
        s.bar_fit = .full
        s.bar_finish = .translucent
        s.bar_showing = .always
        s.bar_size = .small
        s.dock_shown = true
        s.dock_edge = .bottom
        s.dock_fit = .floating
        s.dock_finish = .translucent
        s.dock_showing = .always
        s.dock_size = .large
        s.dock_running = true
        s.dock_launcher = true
        s.dock_zoom = true
        s.window_buttons = .macos
    } else if layout == .gnome {
        s.bar_shown = true
        s.bar_edge = .top
        s.bar_fit = .full
        s.bar_finish = .solid
        s.bar_showing = .always
        s.bar_size = .small
        s.dock_shown = false
        s.dock_showing = .always
        s.dock_running = true
        s.dock_launcher = true
        s.window_buttons = .tilo
    } else {
        s.bar_shown = true
        s.bar_edge = .top
        s.bar_fit = .full
        s.bar_finish = .translucent
        s.bar_showing = .edge_reveal
        s.bar_size = .small
        s.dock_shown = true
        s.dock_showing = .edge_reveal
        s.dock_running = true
        s.dock_launcher = true
        s.window_buttons = .frameless
    }
    if s.dock_launcher and not s.dock_items.any(i -> i.key == "launcher") {
        let launcher = DockItem(key: "launcher", icon: "layout-grid")
        s.dock_items.insert(launcher)
        s.dock_items.move(launcher, to: 0)
    }
    if (layout == .macos or layout == .windows_desktop)
        and not s.bar_parts.any(p -> p.kind == BarPartKind.app_menu) {
        s.bar_parts.insert(BarPart(kind: .app_menu))
        if let brand = s.bar_parts.find(p -> p.kind == BarPartKind.app_menu),
            after = s.bar_parts.find(p -> p.kind == BarPartKind.menu) {
            s.bar_parts.move(brand, after: after)
        }
    }
}

/// Chooses the window frame decoration button style independently of the chrome preset.
action set_window_buttons(s: Shell, style: WindowButtons) (
    icon: .app_window,
    label: "Window buttons",
    group: "Windows",
) {
    s.window_buttons = style
    s.tuned = true
}

/// Puts the focused app's menus on the bar, after the system's: what the app in front can do
/// now, on its resource.
action show_app_menus(s: Shell) (icon: .menu, label: "Show the app's menus", group: "Top bar") {
    require not s.bar_parts.any(p -> p.kind == BarPartKind.app_menu) "The app's menus are on the bar already"
    s.bar_parts.insert(BarPart(kind: .app_menu))
    if let menus = s.bar_parts.find(p -> p.kind == BarPartKind.app_menu),
        brand = s.bar_parts.find(p -> p.kind == BarPartKind.menu) {
        s.bar_parts.move(menus, after: brand)
    }
    s.tuned = true
}

/// Takes the focused app's menus off the bar.
action hide_app_menus(s: Shell) (icon: .menu, label: "Hide the app's menus", group: "Top bar") {
    s.bar_parts.remove_where(p -> p.kind == BarPartKind.app_menu)
    s.tuned = true
}

/// Returns the shell to the preset it was based on, dropping the person's tuning.
action reset(s: Shell) (icon: .rotate_ccw, label: "Back to the preset") {
    require s.tuned "Nothing was changed from the preset"
    apply(s, s.based_on)
}

/// Puts the bar on `edge`.
action bar_on(s: Shell, edge: Edge) (
    icon: .panel_right,
    label: "Move the bar to the {edge}",
    group: "Top bar",
) {
    s.bar_edge = edge
    s.tuned = true
}

action set_bar_fit(s: Shell, fit: Fit) (label: "Bar: {fit}", group: "Top bar") {
    s.bar_fit = fit
    s.tuned = true
}

action set_bar_finish(s: Shell, finish: Finish) (label: "Bar: {finish}", group: "Top bar") {
    s.bar_finish = finish
    s.tuned = true
}

action set_bar_showing(s: Shell, showing: Showing) (label: "Bar: {showing}", group: "Top bar") {
    s.bar_showing = showing
    s.tuned = true
}

action set_bar_size(s: Shell, size: Size) (label: "Bar size: {size}", group: "Top bar") {
    s.bar_size = size
    s.tuned = true
}

/// Shows or hides the top bar: the one control that turns it on and off, so a person sees
/// whether it is on where they press it.
action show_bar(s: Shell, on: Bool (label: "Shown") = not s.bar_shown) (
    icon: .panel_top,
    label: "Show the top bar",
    group: "Top bar",
    on: s.bar_shown,
) {
    s.bar_shown = on
    s.tuned = true
}

/// Moves the dock to `edge`, keeping how it is built.
action dock_on(s: Shell, edge: Edge) (
    icon: .panel_right,
    label: "Move the dock to the {edge}",
    group: "Dock",
) {
    if let other = s.docks.find(d -> d.edge == edge) {
        other.edge = s.dock_edge
    }
    s.dock_edge = edge
    s.tuned = true
}

/// Docks the cards of what is live in the corner `corner` of the display in use.
action dock_cards(s: Shell, corner: CardCorner) (
    icon: .layout_grid,
    label: "Cards at the {corner}",
    group: "Cards",
) {
    s.cards_corner = corner
}

action fit_dock_icons(s: Shell, on: Bool) (label: "Fit icons to the screen", group: "Dock") {
    s.dock_auto_fit = on
    s.tuned = true
}

action set_dock_fit(s: Shell, fit: Fit) (label: "Dock: {fit}", group: "Dock") {
    s.dock_fit = fit
    s.tuned = true
}

action set_dock_finish(s: Shell, finish: Finish) (label: "Dock: {finish}", group: "Dock") {
    s.dock_finish = finish
    s.tuned = true
}

action set_dock_showing(s: Shell, showing: Showing) (label: "Dock: {showing}", group: "Dock") {
    s.dock_showing = showing
    s.tuned = true
}

action set_dock_size(s: Shell, size: Size) (label: "Dock size: {size}", group: "Dock") {
    s.dock_size = size
    s.tuned = true
}

/// Shows or hides the dock: the one control that turns it on and off, so a person sees
/// whether it is on where they press it.
action show_dock(s: Shell, on: Bool (label: "Shown") = not s.dock_shown) (
    icon: .layout_grid,
    label: "Show the dock",
    group: "Dock",
    on: s.dock_shown,
) {
    s.dock_shown = on
    s.tuned = true
}

/// Whether the dock shows the apps running that nobody pinned.
action set_dock_running(s: Shell, on: Bool (label: "In the dock")) (
    label: "Running apps",
    group: "Dock",
) {
    s.dock_running = on
    s.tuned = true
}

action set_dock_status(s: Shell, on: Bool (label: "In the dock")) (
    label: "Device controls",
    group: "Dock",
) {
    s.dock_status = on
    s.tuned = true
}

/// Whether the dock has a launcher entry.
action set_dock_launcher(s: Shell, on: Bool (label: "In the dock")) (
    label: "Launcher entry",
    group: "Dock",
) {
    s.dock_launcher = on
    if on and not s.dock_items.any(i -> i.key == "launcher") {
        s.dock_items.insert(DockItem(key: "launcher", icon: "layout-grid"))
    }
    if not on {
        s.dock_items.remove_where(i -> i.key == "launcher")
    }
    s.tuned = true
}

/// Whether the dock magnifies the item under the pointer.
action set_dock_zoom(s: Shell, on: Bool (label: "Under the pointer")) (
    label: "Magnify the dock",
    group: "Dock",
) {
    s.dock_zoom = on
    s.tuned = true
}

/// How much larger the item under the pointer stands: more is a bolder dock, and nothing
/// leaves every item its size.
action set_dock_zoom_amount(s: Shell, amount: Float (label: "Magnification")) (
    label: "How much the dock magnifies",
    group: "Dock",
) {
    s.dock_zoom_amount = amount
    s.tuned = true
}

/// Puts a bar part with the one it comes before, wherever the part stands now: the one action
/// a drag commits, and the same change from the settings, a shortcut or an agent.
action move_part(s: Shell, part: BarPart, before: BarPart) (icon: .arrow_up_down, label: "Move") {
    require part != before "A part cannot come before itself"
    s.bar_parts.move(part, before: before)
    s.tuned = true
}

/// Puts a bar part at `position`, counted from the leading edge: what a drag that names a
/// place gives.
action place_part(s: Shell, part: BarPart, position: Int) (icon: .arrow_up_down, label: "Move") {
    s.bar_parts.move(part, to: position)
    s.tuned = true
}

/// Shows or hides one part of the bar.
action show_part(s: Shell, part: BarPart, on: Bool (label: "On the bar")) (
    icon: .eye,
    label: "Shown on the bar",
) {
    part.shown = on
    s.tuned = true
}

/// Puts a dock item with the one it comes before: the one action a drag commits.
action move_item(s: Shell, item: DockItem, before: DockItem) (icon: .arrow_up_down, label: "Move") {
    require item != before "An item cannot come before itself"
    s.dock_items.move(item, before: before)
    s.tuned = true
}

/// Puts a dock item at `position`, counted from the leading edge: what a drag that names a
/// place gives. An item the person's document does not hold yet — an app running on the dock
/// that they never pinned, which the dock drew from the shell — is pinned where it lands, so
/// moving an app they already run keeps it on the dock after it closes.
action place_item(s: Shell, item: DockItem, position: Int, after_launcher: Bool = false) (
    icon: .arrow_up_down,
    label: "Move",
) {
    // Only count the fixed launcher if it still leads the list at drop time.
    let at = if after_launcher and s.dock_items.first()?.key == .some("launcher") {
        position + 1
    } else { position }
    if s.dock_items.any(i -> i.key == item.key) {
        let held = s.dock_items.find(i -> i.key == item.key)
        if let known = held { s.dock_items.move(known, to: at) }
    } else {
        let made = DockItem(
            key: item.key,
            title: item.title,
            icon: item.icon,
            pinned: true,
            running: item.running,
            badge: item.badge,
            badge_style: item.badge_style,
            attention: item.attention,
        )
        s.dock_items.insert(made)
        s.dock_items.move(made, to: at)
    }
    s.tuned = true
}

/// Pins a resource or an app to the dock, before `next` (or at the end when no neighbour is
/// named): what dragging one onto the dock does, and what the person does from a menu.
action pin(
    s: Shell,
    key: Text (label: "App"),
    title: Text (label: "Title"),
    icon: Text (label: "Icon"),
    next: Text (label: "Before") = "",
) (icon: .pin, label: "Pin to the dock") {
    require not s.dock_items.any(i -> i.key == key) "{title} is on the dock already"
    let item = DockItem(key: key, title: title, icon: icon, pinned: true)
    s.dock_items.insert(item)
    if let before = s.dock_items.find(i -> i.key == next) {
        s.dock_items.move(item, before: before)
    }
    s.tuned = true
}

/// Takes an item off the dock.
action unpin(s: Shell, item: DockItem) (icon: .pin, label: "Remove from the dock") {
    s.dock_items.remove(item)
    s.tuned = true
}

/// Whether a bar or dock of `when` shows now, given whether the pointer is at its edge
/// (`reached`) and whether a window stands where it rides (`covered`). The view draws it only
/// while this holds; the four settings read as a person reads them: always; while no window
/// stands where it rides; when the pointer comes to its edge; and, hiding after the pointer
/// leaves, back when it comes to the edge or to the bar itself.
///
/// `auto_hide` and `edge_reveal` both show on a reach, so one gesture — the pointer bumping the
/// screen edge — reveals either, and neither shows while a window covers it and the pointer is
/// elsewhere.
fn shows(when: Showing, reached: Bool, covered: Bool) -> Bool {
    if when == .always {
        true
    } else if when == .no_overlap { not covered or reached } else { reached }
}

/// What one display says of its own edges: whether the pointer is at its top or bottom edge, and
/// whether a window stands where a bar or a dock there would ride. The device publishes a row for
/// every display (`device.displays.displays`), so a bar that hides until it is reached for shows
/// on the display reached and on no other.
type Edges {
    bar_reached: Bool
    bar_covered: Bool
    dock_reached: Bool
    dock_covered: Bool
    left_reached: Bool
    left_covered: Bool
    right_reached: Bool
    right_covered: Bool
}

/// The edges of the display this part draws on: its own row of the device's displays, found by the
/// connector the part's screen names. A surface that draws on no display of the device (a page,
/// a shot) has nothing of the device's pointer or its windows on it: no pointer reaches its edge
/// and no window stands where its bar or its dock rides, so its chrome shows as the person set
/// it. The device's summary is no answer there — it is what some other display says, and a page
/// has no share of it.
fn edges_here() -> Edges {
    let connector = device.screen.connector
    if connector != "" {
        let displays = device.displays
        if let display = displays.displays.find(d -> d.connector == connector) {
            return Edges(
                bar_reached: display.bar_reached,
                bar_covered: display.bar_covered,
                dock_reached: display.dock_reached,
                dock_covered: display.dock_covered,
                left_reached: display.left_reached,
                left_covered: display.left_covered,
                right_reached: display.right_reached,
                right_covered: display.right_covered,
            )
        }
    }
    return Edges(
        bar_reached: false,
        bar_covered: false,
        dock_reached: false,
        dock_covered: false,
        left_reached: false,
        left_covered: false,
        right_reached: false,
        right_covered: false,
    )
}

/// Whether the pointer is at `edge` on this display.
fn edge_reached(edges: Edges, edge: Edge) -> Bool {
    if edge == .top {
        edges.bar_reached
    } else if edge == .bottom {
        edges.dock_reached
    } else if edge == .left { edges.left_reached } else { edges.right_reached }
}

/// Whether a window stands along `edge` on this display.
fn edge_covered(edges: Edges, edge: Edge) -> Bool {
    if edge == .top {
        edges.bar_covered
    } else if edge == .bottom {
        edges.dock_covered
    } else if edge == .left { edges.left_covered } else { edges.right_covered }
}

/// Whether the top bar shows now: the person's settings, and what this display says of its edge.
fn bar_shows(s: Shell) -> Bool {
    let edges = edges_here()
    s.bar_shown
        and shows(s.bar_showing, edge_reached(edges, s.bar_edge), edge_covered(edges, s.bar_edge))
}

/// Whether the shell's bar lists the window in front's actions now: the traditional desktop's
/// bar always does (its window menu, at every width), and another bar does while it shows the
/// app's menus part with the room to keep it (`roomy`: the output is expanded or wide, where
/// the part does not give way). Each window's frame is told this fact
/// (`ui.WindowFrame(lists_actions:)`), so the window's own bar keeps its title and the shell's
/// controls alone: each action stands once, in the menu the bar lists it in, never twice.
///
/// The desktop style's chrome (`traditional`), and a shell whose chrome is the traditional
/// desktop's (`bar_is_traditional`), count as one: that bar lists them, so its frames let their
/// bar's actions give way to it.
fn bar_lists_actions(s: Shell, roomy: Bool) -> Bool {
    bar_lists_actions_for(s, roomy, false)
}

/// [`bar_lists_actions`] with `traditional`: the desktop style passes it, so its frames give way
/// to the shell's bar whatever the chrome's own preset.
fn bar_lists_actions_for(s: Shell, roomy: Bool, traditional: Bool) -> Bool {
    if not bar_shows(s) {
        return false
    }
    if traditional or bar_is_traditional(s) {
        return s.bar_parts.any(p -> p.kind == .app_menu and p.shown)
    }
    // On the canvas the bar keeps no window menu (`canvas_keeps`), so its frames keep theirs.
    roomy
        and s.bar_parts.any(
            p -> p.kind == BarPartKind.app_menu
                and p.shown
                and (not frames_style() or canvas_keeps(p)),
        )
}

/// Whether the bar is the traditional desktop's own (`traditional_bar`): its preset, unchanged
/// in what it is based on.
fn bar_is_traditional(s: Shell) -> Bool {
    s.based_on == s.preset and (s.preset == .windows_desktop or s.preset == .macos)
}

/// The dock follows the person's visibility setting on every layout. The
/// editor keeps a dock in reach while its reveal settings are being changed.
fn dock_shows(s: Shell) -> Bool {
    let edges = edges_here()
    s.dock_shown
        and (s.editing != ""
            or shows(
                s.dock_showing,
                edge_reached(edges, s.dock_edge),
                edge_covered(edges, s.dock_edge),
            ))
}

/// A dock that floats over the workspace leaves its edge at the display.
fn dock_reserves_space(s: Shell, compact: Bool) -> Bool {
    // The canvas runs all the way to the bottom behind its floating
    // shortcuts. Moving them to another edge uses the usual layout.
    not (frames_style() and s.dock_edge == .bottom and s.dock_fit == .floating)
        and (compact or s.dock_showing == .always)
        and dock_shows(s)
}

fn side_reserved(s: Shell, edge: Edge, compact: Bool) -> Bool {
    s.docks.any(d -> d.edge == edge) or s.dock_edge == edge and dock_reserves_space(s, compact)
}
