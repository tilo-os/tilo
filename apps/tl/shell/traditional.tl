/// Minimize changes the presentation of this desktop. The session keeps the live
/// place, its geometry and history. A second view of the same resource is independent.
type MinimizedWindow {
    place: Text
    resource: Text
}

fn is_minimized(p: LayoutPlace) -> Bool {
    shown_style() == "so.tilo.shell:desktop"
        and shell.minimized.any(m -> m.place == p.key and m.resource == p.resource)
}

fn minimized_here(a: Layout) -> List<LayoutPlace> {
    if shell.minimized.is_empty() {
        return []
    }
    let here = strips_here(a)
    a.places.filter(p -> not p.leaving and is_minimized(p) and here.any(h -> h.key == p.strip))
}

action minimize_window(s: Shell, key: Text) (label: "Minimize") {
    if let p = layout.places.find(p -> p.key == key) {
        let was_front = front_place(layout) == key
        if not s.minimized.is_empty() {
            s.minimized.remove_where(
                m -> m.place == key
                    or not layout.places.any(q -> q.key == m.place and q.resource == m.resource),
            )
        }
        s.minimized.insert(MinimizedWindow(place: key, resource: p.resource))
        // The dock, the exposed frame and the session must agree before
        // the next window reading. Minimizing a background frame leaves
        // the keyboard where it is.
        if was_front {
            let next = front_place(layout)
            if next != "" and next != key { session.activate(place: the_place(next)) }
        }
    }
}

action restore_window(s: Shell, key: Text) (label: "Restore window") {
    if let held = s.minimized.find(m -> m.place == key) { s.minimized.remove(held) }
    session.activate(place: the_place(key))
}

view minimized_windows(places: List<LayoutPlace>, scale: Float) {
    for p in places {
        // Restore targets grow with the dock. A fixed small button beside a
        // magnifying app can move out from under the pointer on approach.
        let side = shell.dock_edge == .left or shell.dock_edge == .right
        let window = shown_window(p)
        let icon = window?.icon ?? p.shows
        layers(fill: 0) {
            ui.Magnify(
                keep: "restore",
                destination: p.key,
                tile: icon,
                preview: if window?.preview == .some("live")
                    and window?.elsewhere == .some(false) {
                    p.key
                },
                scale: scale,
                zoom: if shell.dock_zoom { shell.dock_zoom_amount } else { 0.0 },
                axis: if side { .vertical } else { .horizontal },
            ) {
                if let w = window {
                    ui.Button(
                        "Restore {place_title(p)}",
                        icon: w.icon,
                        icon_only: true,
                        role: .tile,
                        description: place_title(p),
                        size: if shell.dock_size == .large { .large } else { .regular },
                    ) {
                        on press: restore_window(shell, p.key)
                    }
                } else {
                    ui.Button(
                        "Restore {place_title(p)}",
                        icon: .app_window,
                        icon_only: true,
                        role: .tile,
                        description: place_title(p),
                        size: if shell.dock_size == .large { .large } else { .regular },
                    ) {
                        on press: restore_window(shell, p.key)
                    }
                }
            }
        }
    }
}

/// The traditional desktop (`docs/designs/app-language/shell.md` §4, §8.2 step 5): the preset
/// furthest from the strips and the canvas. Nothing is scrolled or zoomed; every window is a
/// frame floating where the person dropped it over the shell, with its own bar; a top bar
/// across the screen names the focused window and holds its commands the way macOS's action bar
/// does; and the dock rides the bottom edge (`docks.tl`, reused as it is).
///
/// Everything here is a view over resources the session publishes and the shell's own document:
///
/// - a **frame** is the shell's view of one place: the window — the resource drawn through its
///   type's own view (`show(r)`, §8), its header holding its title and actions, or a well a
///   foreign window shows in (§4 `frame_classic`) — with the shell's controls at the end of its
///   one bar;
/// - the **action bar** is the focused place's window's menu: the host fills it with every
///   action `resource(p.resource)` publishes, so the window in front keeps one list of what it can
///   do now, in the app's own words;
/// - the **top bar** is one row, edge to edge: the system menu and the focused window's
///   commands leading, the tasks, the time, who is here, the status, the notifications and the
///   person's own face flush at its trailing edge, as every desktop since 1986 has. The
///   shell's own settings are never there:
///   they are in Settings and the system menu.
///
/// Views name theme roles only: no colour, radius, font or size of their own.
/// The desktop's surface: each placed strip's places as frames over the shell, on the
/// desktop's ground, the frame in front drawn last so it stands on top, exactly where the
/// window policy put it. Each place keeps its canvas point in the layout, so a drag that
/// ends in one arranging action moves the frame and its window together. `lists` says whether
/// the shell's bar lists the window in front's actions (`bar_lists_actions`), as each frame is
/// told: the window's bar then keeps its title and the shell's controls alone.
view traditional_desktop(a: Layout, lists: Bool) {
    state finished: List<Text> = []
    let front = front_place(a)
    let placed = strips_here(a).filter(s -> s.placed)
    ui.Map(name: "Desktop", contain_pins: true, fill) {
        // A frame's trailing edge or corner dragged: the person sizes the window there, the
        // camera's own edge grab. Without it the map follows the pointer and then takes the size
        // back, so the drag teaches a gesture that never lands.
        on resize(target: Text, at: List<Int>): size_place(target, at)
        // A frame's bar carried and let go: the window stands where it was let go, as it does on
        // the canvas. Without it the drop reaches nothing and the window stays where it was.
        on drop(target: host.Resource, at: List<Int>): place_dropped(target, at)
        for s in placed {
            for p in places_of(a, s.key) {
                let tucked = shell.minimized.find(
                    m -> m.place == p.key and m.resource == p.resource,
                )
                if p.key != front and not finished.contains(tucked?.id() ?? "") {
                    desktop_frame(a, s, p, false, lists, tucked, finished)
                }
            }
        }
        for s in placed {
            for p in places_of(a, s.key) {
                if p.key == front and not is_minimized(p) {
                    desktop_frame(a, s, p, true, lists, .none, finished)
                }
            }
        }
    }
}

/// The window in front alone, filling the room it is given: what a compact output shows of the
/// desktop (`desktop`), where windows left where they were would show their corners cut
/// off and the window the person is in could stand behind another.
view front_window(a: Layout, lists: Bool) {
    state finished: List<Text> = []
    layers(fill) {
        if let s = focused_strip(a) {
            if let p = active_place(a, s) {
                frame_classic(a, p, true, lists, false, fill)
            }
        }
        // Let the outgoing window fly over the one it reveals, including when
        // there is no next window. Already minimized places stay in the dock.
        for p in minimized_here(a) {
            if let m = shell.minimized.find(
                    held -> held.place == p.key and held.resource == p.resource,
                ) {
                if not finished.contains(m.id()) {
                    minimizing_frame(p, m, finished)
                }
            }
        }
    }
}

view minimizing_frame(p: LayoutPlace, m: MinimizedWindow, finished: State<List<Text>>) {
    ui.WindowFrame(leaving: true, destination: p.key, control: dock_destination(shell), fill) {
        on departed: set(
            finished,
            finished.filter(id -> shell.minimized.any(held -> held.id() == id)) + [m.id()],
        )
        body: {
            place_content(p)
        }
    }
}

/// Fallback for a hidden dock on this display, in shell pixels. The frame uses
/// the same reduced-motion-aware flight as a window opened from a control.
fn dock_destination(s: Shell) -> List<Int> {
    let width = device.screen.width
    let height = device.screen.height
    if not dock_shows(s) {
        return [width / 2, height - 24]
    }
    if s.dock_edge == .left {
        [28, height / 2]
    } else if s.dock_edge == .right {
        [width - 28, height / 2]
    } else if s.dock_edge == .top { [width / 2, 28] } else { [width / 2, height - 28] }
}

/// One frame on the desktop, at its strip's canvas point and size.
view desktop_frame(
    a: Layout,
    s: LayoutStrip,
    p: LayoutPlace,
    focused: Bool,
    lists: Bool,
    tucked: Option<MinimizedWindow>,
    finished: State<List<Text>>,
) {
    ui.MapPin(
        name: p.key,
        item: p.key,
        x: pin_x(a, s, p),
        y: s.canvas_y,
        width: if s.canvas_width > 0 { s.canvas_width } else { 720 },
        height: if s.canvas_height > 0 { s.canvas_height } else { 480 },
        grows: not s.leaving and tucked == .none,
        leaving: s.leaving or tucked != .none,
    ) {
        // The place this frame stands for: what its edge drag reports, and what a right press
        // points at.
        // A window whose place just left stays at its spot and plays its departure; a window that
        // stands is its frame as this desktop draws it.
        if let m = tucked {
            minimizing_frame(p, m, finished)
        } else if s.leaving {
            leaving_place(s, p)
        } else {
            frame_classic(a, p, focused, lists, true)
        }
    }
}

/// A place's frame (§4): the window, with the shell's controls for the place at the chosen
/// end of its bar. A resource stands drawn through its type's own view, as its app draws it
/// (`show`): its header names it by its title, which comes from the resource and its type, and
/// holds its own actions, and the frame puts its controls at that header's end, so a window has
/// one bar, never the shell's stacked on the app's. A foreign window stands in its well, under
/// the frame's own bar naming the place. The controls stay the shell's, so a press there never
/// reaches the app. The frame tells the window's bar to keep its title and the shell's controls
/// alone (`lists_actions`), the window's own actions in the shell's one menu: the frame's
/// `Window actions` where the shell's bar lists none, else the shell's bar
/// (`bar_lists_actions`). `lists`: the shell's bar already lists them, so the frame's menu gives
/// way, and every action stands once.
view frame_classic(a: Layout, p: LayoutPlace, focused: Bool, lists: Bool, floating: Bool) {
    ui.WindowFrame(
        name: place_title(p),
        destination: p.key,
        glyph: window_glyph(.some(p)),
        focused: focused,
        controls_leading: shell.window_buttons == .macos,
        lists_actions: lists_the_place(p),
        carries: if shell.editing == "" { place_carries(p) } else { "" },
        fill,
    ) {
        // The place outlives its minimized record, so a restore can follow
        // the same dock tile even after the record has been removed.
        // The document its place shows, or the place itself when it shows none (a foreign
        // window), so every frame's bar can be picked up and carried.
        // A press on the window's bar brings it forward, the keyboard in it.
        on press: if shell.editing != "" {
            edit_desktop(shell, "windows")
        } else {
            session.activate(place: the_place(p.key))
        }
        on menu(at): bar_menu(.some(p), at)
        controls: {
            frame_buttons(a, p, focused and lists, floating)
        }
        body: {
            place_view(p, fill)
        }
    }
}

/// What a place is called, on every surface: `p.name`, resolved once by the session for all of
/// them — the window's title and its app's own name (`Groceries — Notes`), or the app alone when
/// the window has no title. A bar, a chip, a switcher row and a search row never disagree, and
/// none of them ever falls back to an app id.
fn place_title(p: LayoutPlace) -> Text {
    if p.name != "" {
        p.name
    } else if p.title != "" { p.title } else if p.shows != "" { p.shows } else { "Window" }
}

/// What a place says of itself, without the app's name joined after it: what it shows, by its own
/// title (an answer by its question, an inbox as Inbox), or the window's name where it has none.
/// A tab's pill says these words while the window's bar names the whole window, and a canvas
/// handle carries them under the place itself.
fn place_own_title(p: LayoutPlace) -> Text {
    if p.title != "" { p.title } else { place_title(p) }
}

/// A frame's controls: its window's one menu, which lists the actions the place's resource
/// publishes and then the way to carry the place to another row, and close. Each is one action of
/// the app's or one arranging action of the session's (`shell:layout`), so a press, a
/// shortcut and an agent change it the same way. Where the shell's bar already names the window in
/// front's resource (`lists`), the frame's menu keeps the shell's controls alone, so every action
/// stands once.
view frame_buttons(a: Layout, p: LayoutPlace, lists: Bool, floating: Bool) {
    // A compact window already occupies the whole desktop. Preserve its saved size.
    let strip = a.strips.find(s -> floating and s.key == p.strip)
    row(gap: .tight, align: .center) {
        if shell.window_buttons == .macos {
            ui.Button("Close", icon: .x, icon_only: true, role: .window_light) {
                on press: if shell.editing != "" {
                    edit_desktop(shell, "windows")
                } else { session.close(place: the_place(p.key)) }
            }
            ui.Button("Minimize", icon: .minus, icon_only: true, role: .window_light) {
                on press: if shell.editing != "" {
                    edit_desktop(shell, "windows")
                } else { minimize_window(shell, p.key) }
            }
            if let s = strip {
                if s.maximized {
                    ui.Button("Restore", icon: .minimize_2, icon_only: true, role: .window_light) {
                        on press: if shell.editing != "" {
                            edit_desktop(shell, "windows")
                        } else {
                            session.maximize_strip(strip: the_strip(s.key), on: false)
                        }
                    }
                } else {
                    ui.Button("Maximize", icon: .maximize_2, icon_only: true, role: .window_light) {
                        on press: if shell.editing != "" {
                            edit_desktop(shell, "windows")
                        } else {
                            session.maximize_strip(strip: the_strip(s.key), on: true)
                        }
                    }
                }
            }
        }
        if shell.editing != "" {
            ui.Button("This window", icon: .app_window, icon_only: true, role: .bar) {
                on press: edit_desktop(shell, "windows")
            }
        } else {
            share_control(.some(p), true)
            ui.MenuButton(
                "This window",
                icon: .app_window,
                icon_only: true,
                role: .bar,
                target: menu_resource(p, lists),
            ) {
                if front_place(a) == p.key and not lists {
                    edit_commands(p, .none)
                }
                ui.MenuItem("Minimize", icon: .minus) {
                    on choose: minimize_window(shell, p.key)
                }
                if let s = strip {
                    if s.maximized {
                        ui.MenuItem("Restore", icon: .minimize_2) {
                            on choose: session.maximize_strip(strip: the_strip(s.key), on: false)
                        }
                    } else {
                        ui.MenuItem("Maximize", icon: .maximize_2) {
                            on choose: session.maximize_strip(strip: the_strip(s.key), on: true)
                        }
                    }
                }
                if a.rows.len() > 1 {
                    ui.MenuSeparator()
                    for r in a.rows {
                        if r.key != strip_row(a, p.strip) {
                            ui.MenuItem(r.name, icon: .navigation) {
                                on choose: session.move(the_place(p.key), row: the_row(r.key))
                            }
                        }
                    }
                }
                ui.MenuSeparator()
                ui.MenuItem("Close", icon: .x) {
                    on choose: session.close(place: the_place(p.key))
                }
            }
        }
        if shell.window_buttons != .macos and shell.window_buttons != .frameless {
            ui.Button("Minimize", icon: .minus, icon_only: true, role: .bar) {
                on press: if shell.editing != "" {
                    edit_desktop(shell, "windows")
                } else { minimize_window(shell, p.key) }
            }
            if let s = strip {
                if s.maximized {
                    ui.Button(
                        "Restore",
                        icon: if shell.window_buttons == .windows { .copy } else { .minimize_2 },
                        icon_only: true,
                        role: .bar,
                    ) {
                        on press: if shell.editing != "" {
                            edit_desktop(shell, "windows")
                        } else {
                            session.maximize_strip(strip: the_strip(s.key), on: false)
                        }
                    }
                } else {
                    ui.Button(
                        "Maximize",
                        icon: if shell.window_buttons == .windows {
                            .square
                        } else { .maximize_2 },
                        icon_only: true,
                        role: .bar,
                    ) {
                        on press: if shell.editing != "" {
                            edit_desktop(shell, "windows")
                        } else {
                            session.maximize_strip(strip: the_strip(s.key), on: true)
                        }
                    }
                }
            }
            ui.Button("Close", icon: .x, icon_only: true, role: .bar) {
                on press: if shell.editing != "" {
                    edit_desktop(shell, "windows")
                } else { session.close(place: the_place(p.key)) }
            }
        }
    }
}

/// The focused resource's actions on a custom bar. A foreign surface
/// has no local resource and gets the shell's window commands instead.
view action_bar(a: Layout) {
    if let s = focused_strip(a), p = active_place(a, s) {
        if let r = placed_resource(p.resource) {
            ui.MenuButton(
                place_title(p),
                icon: .app_window,
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
                target: r,
            )
        } else {
            window_commands(a, p)
        }
    }
}

/// How much room the top bar has: for the focused window's menu, and for its parts.
enum BarRoom {
    /// The most: the menu by its window's name, the tasks and who is here too.
    roomy
    /// The menu by its window's name, but not the tasks and who is here.
    menus
    /// Icon buttons for document actions and window commands.
    one
}

/// The strip in front: the one whose window has the keyboard on this device, else the first
/// that has a place on the desktop.
fn focused_strip(a: Layout) -> Option<LayoutStrip> {
    let here = strips_here(a).filter(h -> not h.leaving)
    if shell.minimized.is_empty() {
        return here.find(s -> s.key == a.front) ?? here.find(s -> s.placed)
    }
    let visible = a.places.filter(p -> not p.leaving and not is_minimized(p))
    if let named = here.find(s -> s.key == a.front and visible.any(p -> p.strip == s.key)) {
        return .some(named)
    }
    // Follow the same ordering as Alt+Tab. The layout can arrive before
    // the device reading, so keep the first local frame as a fallback.
    let placed = here.filter(s -> s.placed and visible.any(p -> p.strip == s.key))
    for w in device.windows.all.filter(w -> not w.elsewhere).sort_by(w -> w.recency) {
        if let p = visible.find(p -> p.key == w.key) {
            if let strip = placed.find(s -> s.key == p.strip) {
                return .some(strip)
            }
        }
    }
    placed.first()
}

/// The place in front of `s`: its active place, else the first one it holds.
fn active_place(a: Layout, s: LayoutStrip) -> Option<LayoutPlace> {
    let held = places_of(a, s.key).filter(p -> not p.leaving and not is_minimized(p))
    if let chosen = held.find(p -> p.key == s.active) { chosen } else { held.first() }
}

/// The key of the window in front: the focused strip's place in front; empty for none.
fn front_place(a: Layout) -> Text {
    if let s = focused_strip(a) {
        if let p = active_place(a, s) {
            return p.key
        }
    }
    ""
}

/// The resource a place shows, as its own type (`resource(id)`), so this view reads the same
/// actions the app's window header does. `.none` for a place showing no resource this store
/// holds.
fn placed_resource(id: Text) -> Option<host.Resource> {
    if id != "" { resource(id) }
}

/// The shell's own commands on a window whose document it cannot read (a foreign surface): its
/// name, moving it to another row, and closing it.
view window_commands(a: Layout, p: LayoutPlace) {
    ui.MenuButton(
        place_title(p),
        icon: .app_window,
        role: .bar,
        size: if shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
    ) {
        for r in a.rows {
            if r.key != strip_row(a, p.strip) {
                ui.MenuItem(r.name, icon: .navigation) {
                    on choose: session.move(the_place(p.key), row: the_row(r.key))
                }
            }
        }
        ui.MenuItem("Close", icon: .x) {
            on choose: session.close(place: the_place(p.key))
        }
    }
}

template view edit_commands(p: LayoutPlace, section: Option<Text>) {
    ui.MenuItem("Undo", icon: .undo_2, group: section) {
        on choose: session.edit_selection(tab: p.key, command: "undo")
    }
    ui.MenuItem("Redo", icon: .redo_2, group: section) {
        on choose: session.edit_selection(tab: p.key, command: "redo")
    }
    if section == .none {
        ui.MenuSeparator()
    }
    ui.MenuItem("Cut", icon: .scissors, group: section) {
        on choose: session.edit_selection(tab: p.key, command: "cut")
    }
    ui.MenuItem("Copy", icon: .copy, group: section) {
        on choose: session.edit_selection(tab: p.key, command: "copy")
    }
    ui.MenuItem("Paste", icon: .clipboard, group: section) {
        on choose: session.edit_selection(tab: p.key, command: "paste")
    }
    ui.MenuItem("Select all", group: section) {
        on choose: session.edit_selection(tab: p.key, command: "select-all")
    }
    ui.MenuSeparator()
}

template view window_menu_items(a: Layout, s: LayoutStrip, p: LayoutPlace) {
    if shown_style() == "so.tilo.shell:desktop" {
        ui.MenuItem("Minimize", icon: .minus) {
            on choose: minimize_window(shell, p.key)
        }
    }
    ui.MenuItem(if s.maximized { "Restore" } else { "Maximize" }, icon: .maximize_2) {
        on choose: session.maximize_strip(strip: the_strip(s.key), on: not s.maximized)
    }
    for r in a.rows {
        if r.key != strip_row(a, p.strip) {
            ui.MenuItem(r.name, icon: .navigation) {
                on choose: session.move(the_place(p.key), row: the_row(r.key))
            }
        }
    }
    ui.MenuSeparator()
    for held in strips_here(a) {
        for each in places_of(a, held.key) {
            if not each.leaving {
                ui.MenuItem(place_title(each), checked: each.key == p.key) {
                    on choose: restore_window(shell, each.key)
                }
            }
        }
    }
}

template view window_view_commands(window: Option<device.Window>) {
    if let w = window {
        if let bar = w.bar {
            if bar.back {
                ui.MenuItem("Back", icon: .arrow_left) {
                    on choose: session.bar_back(tab: w.key)
                }
            }
            if bar.forward {
                ui.MenuItem("Forward", icon: .arrow_right) {
                    on choose: session.bar_forward(tab: w.key)
                }
            }
            if bar.sidebar {
                ui.MenuItem("Sidebar", icon: .panel_left, checked: bar.sidebar_on) {
                    on choose: session.bar_sidebar(tab: w.key)
                }
            }
            if let v = bar.views {
                for c in v.choices {
                    ui.MenuItem(c.label, checked: c.id == v.chosen, group: v.name) {
                        on choose: session.bar_action(tab: w.key, id: c.id)
                    }
                }
            }
        }
        ui.MenuItem("History of this window", icon: .history) {
            on choose: show_window_history(w)
        }
        ui.MenuItem("Full screen", icon: .monitor, checked: w.fullscreen) {
            on choose: session.fullscreen(group: w.group_key, on: not w.fullscreen)
        }
        ui.MenuSeparator()
    }
}

template view app_leading(window: Option<device.Window>) {
    if let w = window, bar = w.bar {
        for a in bar.leading {
            bar_item(w, a)
        }
    }
}

template view layout_edits() {
    ui.MenuItem("Undo layout change", icon: .undo_2) {
        on choose: session.undo()
    }
    ui.MenuItem("Redo layout change", icon: .redo_2) {
        on choose: session.redo()
    }
}

template view app_edits(window: Option<device.Window>) {
    if let w = window, bar = w.bar {
        for a in bar.actions.filter(a -> a.items.is_empty()) {
            bar_item(w, a)
        }
        if bar.actions.any(a -> a.items.is_empty()) {
            ui.MenuSeparator()
        }
    }
}

template view app_action_groups(w: device.Window) {
    if let bar = w.bar {
        for group in bar.actions.filter(g -> not g.items.is_empty()) {
            for command in group.items {
                ui.MenuItem(
                    command.name,
                    icon: command.icon,
                    checked: command.on,
                    disabled: not command.enabled,
                    group: group.name,
                ) {
                    on choose: session.bar_action(tab: w.key, id: command.id)
                }
            }
        }
    }
}

/// A resource target supplies a whole menu. Keep the shell commands
/// in a separate button so they also work on a foreign surface.
view compact_desktop_menus(a: Layout, s: LayoutStrip, p: LayoutPlace) {
    let window = shown_window(p)
    let size = shell.bar_size
    if let r = placed_resource(p.resource) {
        if let w = window {
            ui.MenuButton(
                place_title(p),
                icon: w.icon,
                icon_only: true,
                role: .bar,
                size: if size == .small {
                    .small
                } else if size == .large { .large } else { .regular },
                target: r,
            )
        } else {
            ui.MenuButton(
                place_title(p),
                icon: .file_text,
                icon_only: true,
                role: .bar,
                size: if size == .small {
                    .small
                } else if size == .large { .large } else { .regular },
                target: r,
            )
        }
    }
    ui.MenuButton(
        "Window",
        icon: .menu,
        icon_only: true,
        role: .bar,
        size: if size == .small { .small } else if size == .large { .large } else { .regular },
    ) {
        ui.MenuItem("New window", icon: .plus) {
            on choose: session.open_app(app: p.shows)
        }
        if let w = window {
            ui.MenuItem("Search this window", icon: .search) {
                on choose: find_in_window(w)
            }
        }
        app_leading(window)
        edit_commands(p, .some("Edit"))
        app_edits(window)
        layout_edits()
        ui.MenuSeparator()
        if let w = window {
            app_action_groups(w)
        }
        window_menu_items(a, s, p)
        ui.MenuSeparator()
        window_view_commands(window)
        ui.MenuItem("Close window", icon: .x) {
            on choose: session.close(place: the_place(p.key))
        }
    }
}

/// The foreground app owns its resource commands. The shell owns navigation,
/// layout and window management and resolves all of them from the same place.
view desktop_menus(a: Layout, s: LayoutStrip, p: LayoutPlace, part: BarPart, bar_width: Float) {
    let window = shown_window_of(.some(p))
    let program = if let held = window {
        held.origin_app
    } else {
        device.apps.installed.find(program -> program.key == p.shows)?.name
            ?? p.name.split(" — ").last()
            ?? p.name
    }
    // Use the width of the entire bar. Measuring this menu after it
    // collapses would keep it narrow even when the window grows.
    // Use the app icon before grouping menus. A long name should never
    // cost a person the direct File and Edit commands or truncate the time.
    let actions = if let w = window, bar = w.bar {
        bar.actions.any(a -> not a.items.is_empty())
    } else { false }
    let larger = if shell.bar_size == .large {
        8.0
    } else if shell.bar_size == .regular { 4.0 } else { 0.0 }
    let needed = 30.0 + larger + if actions { 5.0 } else { 0.0 }
    let glyph = bar_width < needed + (program.len() - 6).max(0).to_float() * 0.6
    if bar_width < needed {
        if shell.editing != "" {
            bar_icon_target(part)
        } else {
            compact_desktop_menus(a, s, p)
        }
    } else if shell.editing != "" {
        // Select the whole group from any of its visible titles. Preview
        // restores the real menu targets, including this resource's File.
        if glyph {
            bar_icon_target(part)
        } else {
            bar_menu_target(part, program)
        }
        if placed_resource(p.resource) != .none {
            bar_menu_target(part, "File")
        }
        bar_menu_target(part, "Edit")
        bar_menu_target(part, "View")
        if actions {
            bar_menu_target(part, "Actions", small: true)
        }
        bar_menu_target(part, "Window")
    } else {
        ui.MenuButton(
            program,
            icon: if glyph and (window?.icon ?? "") != "" {
                window?.icon
            } else if glyph { .app_window },
            icon_only: glyph,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            ui.MenuItem("New window", icon: .plus) {
                on choose: session.open_app(app: p.shows)
            }
            app_leading(window)
            ui.MenuItem("Close window", icon: .x) {
                on choose: session.close(place: the_place(p.key))
            }
        }
        if let r = placed_resource(p.resource) {
            ui.MenuButton(
                "File",
                role: .bar,
                size: if shell.bar_size == .small {
                    .small
                } else if shell.bar_size == .large { .large } else { .regular },
                target: r,
            )
        }
        ui.MenuButton(
            "Edit",
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            edit_commands(p, .none)
            app_edits(window)
            layout_edits()
            if let w = window {
                ui.MenuSeparator()
                ui.MenuItem("Search this window", icon: .search) {
                    on choose: find_in_window(w)
                }
            }
        }
        ui.MenuButton(
            "View",
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            window_view_commands(window)
            workspace_view_menu()
            ui.MenuSeparator()
            ui.MenuItem("Edit desktop", icon: .settings) {
                on choose: edit_desktop(shell, "dock")
            }
        }
        if actions {
            if let w = window {
                ui.MenuButton("Actions", role: .bar, size: .small) {
                    app_action_groups(w)
                }
            }
        }
        ui.MenuButton(
            "Window",
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            window_menu_items(a, s, p)
        }
    }
}

view bar_menu_target(part: BarPart, title: Text, small: Bool = false) {
    ui.Button(
        title,
        role: .bar,
        size: if small or shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
        toggled: shell.editing == "bar" and shell.editing_shortcut == part.id(),
    ) {
        on press: edit_desktop(shell, "bar", part.id())
    }
}

view bar_icon_target(part: BarPart) {
    ui.Button(
        part_name(part.kind),
        icon: part.kind.icon(),
        icon_only: true,
        role: .bar,
        size: if part.kind == .menu or shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
        toggled: shell.editing == "bar" and shell.editing_shortcut == part.id(),
    ) {
        on press: edit_desktop(shell, "bar", part.id())
    }
}

view traditional_bar() {
    let a = layout
    let span = space.width
    let room = if space.width_class == .wide {
        BarRoom.roomy
    } else if space.compact { BarRoom.one } else { BarRoom.menus }
    let s = shell
    let sharing = not device.shares.sharing.is_empty() or not device.shares.starting.is_empty()
    let recording = not device.sound.uses.is_empty()
    // At large text sizes share one tray menu, as on a narrow taskbar.
    // Never bring back a clock or status group the person turned off.
    let snug = room == .menus and span < 35.0
    let tight_tray = space.compact
        and (space.width < 19.0 or sharing or recording)
        and s.bar_parts.any(part -> part.shown and part.kind == .clock)
        and s.bar_parts.any(part -> part.shown and part.kind == .status)
    row(
        gap: if room == .roomy { .related } else if tight_tray or snug { .none } else { .tight },
        align: .center,
        fill,
    ) {
        for part in s.bar_parts {
            if part.shown {
                if s.editing != "" and part.kind == .menu {
                    bar_icon_target(part)
                } else if part.kind == .menu {
                    ui.MenuButton("Tilo", icon: .tilo, icon_only: true, role: .bar, size: .small) {
                        ui.MenuItem("Overview", icon: .layout_grid) {
                            on choose: session.overview()
                        }
                        ui.MenuItem("Edit desktop", icon: .settings) {
                            on choose: edit_desktop(s, "bar")
                        }
                        ui.MenuItem("Settings for {style_title()}", icon: .settings) {
                            on choose: open_style_settings(s)
                        }
                        ui.MenuSeparator()
                        workspace_view_menu()
                    }
                } else if part.kind == .app_menu {
                    if s.editing != ""
                        and room == .one
                        and (focused_strip(a) != .none or not minimized_here(a).is_empty()) {
                        bar_icon_target(part)
                    } else if let held = focused_strip(a), p = active_place(a, held) {
                        if room == .one {
                            compact_desktop_menus(a, held, p)
                        } else {
                            desktop_menus(a, held, p, part, span)
                        }
                    } else if s.editing != "" and not minimized_here(a).is_empty() {
                        bar_menu_target(part, "Window", small: true)
                    } else if not minimized_here(a).is_empty() {
                        ui.MenuButton(
                            "Window",
                            icon: if room == .one { .menu },
                            icon_only: room == .one,
                            role: .bar,
                            size: .small,
                        ) {
                            for p in minimized_here(a) {
                                ui.MenuItem(place_title(p)) {
                                    on choose: restore_window(shell, p.key)
                                }
                            }
                        }
                    }
                } else if part.kind == .spacer {
                    spacer
                } else if part.kind == .people {
                    if room == .roomy and s.editing != "" and layout.people.is_empty() {
                        bar_icon_target(part)
                    } else if room == .roomy {
                        people_button(hide_faces: false)
                    }
                } else if part.kind == .status {
                    // Keep Stop available after switching or minimizing the shared window.
                    // The camera and microphone already open the device controls.
                    if sharing {
                        continuity_offer(room == .roomy, true)
                    }
                    capture_status(true)
                    if not space.compact or not (sharing or recording) {
                        if not space.compact and (room == .roomy or not recording) {
                            volume_status()
                        }
                        network_status()
                        battery_status(space.compact)
                    }
                    if tight_tray {
                        clock_or_news(true, true, true, true)
                    } else if s.editing != "" {
                        bell(false, part.id())
                        ui.Button(
                            part_name(part.kind),
                            faces: [invoker],
                            role: .bar,
                            size: if s.bar_size == .small {
                                .small
                            } else if s.bar_size == .large { .large } else { .regular },
                            toggled: s.editing == "bar" and s.editing_shortcut == part.id(),
                        ) {
                            on press: edit_desktop(s, "bar", part.id())
                        }
                    } else {
                        bell(false, "")
                        person_menu(false)
                    }
                } else if part.kind == .clock and not tight_tray {
                    if s.editing != "" and device.time.clock != "" {
                        bar_menu_target(part, device.time.clock, small: space.compact)
                    } else {
                        clock_or_news(
                            space.compact or snug,
                            bar_is_narrow(space.width),
                            false,
                            false,
                        )
                    }
                } else if room == .roomy {
                    bar_part(part, false, false, true, false)
                }
            }
        }
    }
}
