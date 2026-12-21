/// The strips shell: the person's layout drawn as rows of windows (docs/designs/app-language/
/// shell.md §2, §3). A *row* is a band across the shell holding *strips*, a *strip* is a column of
/// *places*, and a *place* is one window. A window is a window: its strip fills the room the row
/// gives it, its bar runs across its top edge, and its content fills everything under that one
/// bar. A strip of several places shows them as its tabs, the place in front filling the window;
/// a strip of one place is a window of one, its bar the place's own header — or, for a place
/// whose app draws none (a terminal, a foreign window), the frame's bar naming it, and on a
/// window nobody is in, that window's decorations alone.
///
/// The frame is `ui.WindowFrame`: one window bar for the whole shell, with the window's own
/// controls in a pill of the floating material at its trailing end, so a person sees the same
/// bar here as on the frames, the frameless canvas and the traditional desktop. Every arranging change is
/// one of the session's published actions (`shell:layout`): a press, a tab, a script and an
/// agent arrange the same way, attributed and undoable.
///
/// Rows of several strips stand side by side across the row's width, each strip taking the share
/// its own width names against the rest: a row of more windows than it holds gives each a
/// narrower window rather than pushing one off the screen, so every window of the row stays on it,
/// on a phone as on a laptop.
/// The places of the strip `strip`, in the order the document keeps them.
fn places_of(a: Layout, strip: Text) -> List<LayoutPlace> {
    a.places.filter(p -> p.strip == strip)
}

/// The layout also holds the other workspaces for the overview. Only the
/// workspace in front contributes windows to this display's desktop.
fn strips_here(a: Layout) -> List<LayoutStrip> {
    if let workspace = shown_workspace(a) {
        return a.strips.filter(
            s -> s.workspace == workspace.key and s.display == device.screen.output,
        )
    }
    return []
}

/// The strips the row `row` holds on the display this part draws on, in the document's order: a
/// shell over several displays draws each display's own strips, so every window stands on the
/// display the person put it on rather than on all of them. A floating window stands over the row
/// rather than in it (`floating_strips`).
fn strips_of(a: Layout, row: Text) -> List<LayoutStrip> {
    a.strips.filter(s -> s.row == row and s.display == device.screen.output and not s.floating)
}

/// The windows floating over the workspace the shell shows, on the display this part draws on,
/// in the document's order: each stands where the layout keeps it, over the rows and the shell's
/// bar. Its bar is a window's bar like any other: a press brings it forward, and carrying it by
/// the bar moves it, into a gap of its strip or to where it is let go.
fn floating_strips(a: Layout) -> List<LayoutStrip> {
    strips_here(a).filter(s -> s.floating and s.float_width > 0)
}

/// Whether a strip of the row `row` holds a window.
fn row_holds_a_window(a: Layout, row: Text) -> Bool {
    for s in a.strips.filter(s -> s.row == row) {
        if not places_of(a, s.key).is_empty() {
            return true
        }
    }
    return false
}

/// The rows of the workspace `workspace`, in the document's order.
fn rows_of(a: Layout, workspace: Text) -> List<LayoutRow> {
    a.rows.filter(r -> r.workspace == workspace)
}

/// Whether the row the strip `s` stands in is one this part's display shows: a strip in a row
/// another display keeps is drawn there, never here.
fn strip_row_shown_here(a: Layout, s: LayoutStrip) -> Bool {
    if let r = a.rows.find(r -> r.key == s.row) {
        return row_shown_here(a, r)
    }
    return true
}

/// Whether the row `r` is one the display this part draws shows: one display shows every row,
/// and displays the person works on apart each keep the row they show while the person works on
/// another, so a part draws its own display's rows and never the one in front on the display
/// beside it. Where the session names no row for this display (a page on the web, which knows no
/// display), every row is shown.
fn row_shown_here(a: Layout, r: LayoutRow) -> Bool {
    if r.shown_on.any(d -> d == device.screen.output) {
        return true
    }
    return not a.rows.any(
        x -> x.workspace == r.workspace and x.shown_on.any(d -> d == device.screen.output),
    )
}

/// The row the person is at among `rows` on this part's display, which the strip count numbers and
/// the strip before is reached from: the row in front where this display shows it, else the row
/// the session names this display as keeping while the person works on another.
fn row_in_front_here(a: Layout, rows: List<LayoutRow>) -> Option<LayoutRow> {
    if let front = rows.find(r -> r.current and row_shown_here(a, r)) {
        return front
    }
    rows.find(r -> r.shown_on.any(d -> d == device.screen.output))
}

/// The strip the shell shows in front: the one whose window has the keyboard on this device, as
/// the session reads it, or the window that came last while none has.
fn strip_in_front(a: Layout) -> Text {
    if a.front != "" { a.front } else { a.strips.last()?.key ?? "" }
}

/// A maximized window fills its display only while its workspace is in front.
/// Other workspaces keep their maximized windows for when the person returns.
fn maximized_strips(a: Layout) -> List<LayoutStrip> {
    strips_here(a).filter(s -> s.maximized and strip_row_shown_here(a, s))
}

/// The style switch: every style every installed package offers, the one in use lit, so a
/// person moves between the shipped four and any they or their agent wrote, as shell.md §6
/// picks. Each is listed by its own doc line, in its author's words. Switching keeps every
/// place where it was, drawn the other way. The shell carries it in its own bar (`style_menu`);
/// this is the page Settings shows.
view style_switch(v: Viewing) {
    row(gap: .tight, align: .center, wrap: true) {
        for key in workspace_views() {
            ui.Chip(workspace_view_name(key), selected: matches_view(key)) {
                on press: use_workspace_view(v, key)
            }
        }
        installed_styles(v)
    }
}

template view installed_styles(v: Viewing) {
    for style in styles.installed.offered {
        if style_listed(style) and not built_in_view(style.style) {
            ui.Chip(style_label(style), selected: v.style == style.style) {
                on press: show_style(v, style.style)
            }
        }
    }
}

// Keep chrome customisation independent. These are the starting combinations.
fn workspace_views() -> List<Text> {
    ["strips", "canvas", "windows", "macos"]
}

fn built_in_view(style: Text) -> Bool {
    style == "so.tilo.shell:frames"
        or style == "so.tilo.shell:desktop"
        or style == "so.tilo.shell:strips"
}

fn workspace_view_name(key: Text) -> Text {
    if key == "canvas" {
        "Canvas"
    } else if key == "macos" { "macOS" } else if key == "windows" { "Windows" } else { "Strips" }
}

fn matches_view(key: Text) -> Bool {
    if key == "canvas" {
        frames_style()
    } else if key == "strips" {
        shown_style() == "so.tilo.shell:strips"
    } else {
        // Both use the same window manager. A custom desktop with a Tilo
        // dock must still be able to choose the Windows taskbar or macOS menus.
        shown_style() == "so.tilo.shell:desktop"
            and (key == "windows" and shell.preset == .windows
                or key == "macos" and shell.preset == .macos)
    }
}

action use_workspace_view(v: Viewing, key: Text) (label: "Switch layout") {
    require workspace_views().contains(key) "Unknown layout"
    if matches_view(key) {
        return
    }
    if key == "canvas" {
        apply(shell, .tilo)
        v.style = "so.tilo.shell:frames"
    } else if key == "strips" {
        apply(shell, .tilo)
        set_strips_tabs(shell, true)
        v.style = "so.tilo.shell:strips"
    } else {
        apply(shell, if key == "macos" { .macos } else { .windows })
        v.style = "so.tilo.shell:desktop"
    }
}

template view workspace_view_menu() {
    for key in workspace_views() {
        ui.MenuItem(workspace_view_name(key), checked: matches_view(key)) {
            on choose: use_workspace_view(viewing, key)
        }
    }
    for style in styles.installed.offered {
        if style_listed(style) and not built_in_view(style.style) {
            ui.MenuItem(style_label(style), checked: shown_style() == style.style) {
                on choose: show_style(viewing, style.style)
            }
        }
    }
}

/// A style's one name everywhere — the bar's menu title, its menu items and the Settings page:
/// its doc line, or its view's name when its author wrote none. A style a package offers but
/// cannot name — a package that carries no description that reads — is named by its package, so
/// no menu lists a blank row a person cannot read or pick.
fn style_label(style: styles.Style) -> Text {
    if style.line != "" {
        style.line
    } else if style.name != "" { style.name } else { style.package }
}

/// Whether a style is one a person can pick: a named style, or one whose package is named. A
/// style nothing names (no view, no doc line, no package) stands for nothing in the shell, so
/// the switch lists none: an empty row is a band of the panel with nothing in it.
fn style_listed(style: styles.Style) -> Bool {
    style.line != "" or style.name != "" or style.package != ""
}

/// The style the shell shows, named in the bar's menu by the same name it is listed under
/// (`style_label`): one name for a style in the bar and in Settings, never a different one in the
/// bar than in the one in the list. The name comes from the session's reading of the person's
/// choice (`shown_style`), so the bar is drawn whether or not the record it came from can be read.
fn style_title() -> Text {
    for key in workspace_views() {
        if matches_view(key) {
            return workspace_view_name(key)
        }
    }
    if let chosen = styles.installed.offered.find(s -> s.style == shown_style()) {
        return style_label(chosen)
    }
    "Strips"
}

/// The style the shell shows as a menu of the bar's own: the same switch the Settings page
/// offers, where the person passes it in the shell, so the shell's windows start at the bar's edge
/// and no second row stands between them and it. The menu names the style the shell shows, so the
/// bar says what a person is looking at; its items list every style by its own doc line. On a
/// compact bar (`compact`, the bar's room) it is its icon.
view style_menu(compact: Bool) {
    ui.MenuButton(
        "Showing {style_title()}",
        icon: .layout_grid,
        role: .bar,
        size: if shell.bar_size == .small {
            .small
        } else if shell.bar_size == .large { .large } else { .regular },
        icon_only: compact,
    ) {
        workspace_view_menu()
        // The one settings place a style's own settings live in (`shell.md` §6): the menu opens
        // them where the style was picked, so a person changes the shell they look at without
        // hunting for an app. The entry says which
        // style's settings it opens, by the same name the menu lists the style under.
        ui.MenuItem("Settings for {style_title()}", icon: .settings) {
            on choose: open_style_settings(shell)
        }
    }
}

/// The shell's windows, filling the room between the bar and the dock: the maximized strips alone
/// when one is, else the rows of the workspace in front this display shows, each with its strips
/// side by side. The rows
/// stand in a shell that fills the room it is given, so a window takes the shell's height and its
/// app is the whole of it under the window's one bar.
///
/// A shell holds every workspace the person is in and shows one: the one in front (the session's
/// `current`). The others are a switch away in the bar, not a second shell under this one, so the
/// view draws the front workspace's rows and no other's — two workspaces side by side would halve
/// the room every window has, and an empty one would take half of it for nothing.
view strips_view(a: Layout, lists: Bool, shared: Text) {
    let maximizing = maximized_strips(a)
    if not maximizing.is_empty() {
        row(gap: .group, fill) {
            for s in maximizing {
                strip_window(a, s, lists, shared, fill(1))
            }
        }
    } else if let workspace = shown_workspace(a) {
        if workspace_holds_nothing(a, workspace.key) {
            // The wallpaper cannot guarantee contrast. Give the actions
            // a theme surface, edge to edge when the band is narrow.
            if space.compact {
                ui.Chrome(shape: .square, material: .calm, fill: 1) {
                    scroll(axis: .vertical, fill) {
                        page {
                            start_cards(true)
                        }
                    }
                }
            } else {
                // Keep the launch actions beside default edge widgets even
                // when the centred page would reach under them.
                let right = start_widget_room(.calendar)
                    .max(start_widget_room(.team))
                    .max(start_widget_room(.music))
                let left = start_widget_room(.system_monitor)
                let band = space.width * space.rem
                let spare = ((band - 764.0) / 2.0).max(0.0)
                let tight = band - left - right < 24.0 * space.rem
                row(gap: .none, align: .stretch, fill) {
                    if left > spare and not tight {
                        let rail = 1rem * (left / space.rem)
                        stack(min: rail, max: rail) {
                        }
                    }
                    scroll(axis: .vertical, fill) {
                        page {
                            row(distribute: .center) {
                                ui.Chrome(shape: .rounded, material: .calm) {
                                    start_cards(
                                        band - left - right < 36.0 * space.rem
                                            or space.height < 42.0,
                                    )
                                }
                            }
                        }
                    }
                    if right > spare {
                        let rail = 1rem * (right / space.rem)
                        stack(min: rail, max: rail) {
                        }
                    }
                }
            }
        } else {
            workspace_rows(a, workspace.key, lists, shared, space.compact, fill)
        }
    } else if a.waiting {
        // The person's workspace is on its way: its windows stand here once it is, and nothing
        // that may not be theirs is drawn before.
        ui.Skeleton(.page)
    } else {
        // A shell the session has published no workspace of yet: it holds nothing to draw.
        scroll(axis: .both) {
            stack(gap: .group, fill) {
                ui.EmptyState("No window here yet", inline: true)
            }
        }
    }
}

/// The workspace the shell shows: the one in front, else the first it holds — a shell that has not
/// said which is in front still shows its first rather than nothing.
fn shown_workspace(a: Layout) -> Option<LayoutWorkspace> {
    if let current = a.workspaces.find(w -> w.current) {
        return current
    }
    a.workspaces.first()
}

/// Whether the workspace `workspace` shows no window at all: every strip it holds is empty, so
/// the shell has nothing to draw and offers the start cards instead.
fn workspace_holds_nothing(a: Layout, workspace: Text) -> Bool {
    for s in a.strips.filter(s -> s.workspace == workspace) {
        if not places_of(a, s.key).is_empty() {
            return false
        }
    }
    return true
}

/// A single scroll holds all the ways into an empty workspace.
view start_cards(short: Bool) {
    let roomy = space.height >= 42.0
    // The session already orders personal opens first. Bound lookups
    // even when a long history starts with removed resources.
    let recent = layout.recents
        .take(6)
        .filter(r -> r.mine and resource(r.resource) != .none)
        .take(if roomy { 3 } else { 1 })
    let narrow = space.width < 21.0
    stack(
        gap: if roomy { .section } else { .sibling },
        padding: if space.compact { .none } else { .section },
    ) {
        row(gap: .sibling, align: .center, wrap: true) {
            // A side dock can leave less than twelve ems on a phone.
            // Let the launcher wrap below the heading in that space.
            stack(gap: .tight, fill, min: if short { 8rem } else { 21rem }) {
                ui.Text("Start something", role: if short { .title } else { .large_title })
                if not short and recent.is_empty() {
                    ui.Text(
                        "Open an app or invite someone to this workspace.",
                        role: .body,
                        secondary: true,
                    )
                }
            }
            ui.Button(
                "Open an app",
                icon: .layout_grid,
                role: .primary,
                description: "Browse all apps",
                icon_only: narrow,
            ) {
                on press: device.show_surface(device.overlays, surface: "launcher")
            }
        }
        grid(min: if short { 8rem } else { 13rem }, gap: .sibling) {
            for notes in [true, false] {
                let name = if notes { "Notes" } else { "Tasks" }
                ui.Card(accessible_name: name) {
                    on activate: session.launchpad(card: if notes { "notes" } else { "tasks" })
                    body: {
                        row(gap: if narrow { .tight } else { .related }, align: .center) {
                            ui.Icon(
                                if notes { .notebook } else { .list_checks },
                                size: if narrow {
                                    .regular
                                } else if short and not roomy { .large } else { .preview },
                                tile: true,
                            )
                            stack(gap: .tight, fill) {
                                ui.Text(name, role: .label)
                                if not short {
                                    ui.Text(
                                        if notes {
                                            "Write ideas down"
                                        } else { "Plan what to do next" },
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        if not recent.is_empty() {
            stack(gap: .tight) {
                if roomy {
                    row(gap: .related, align: .center) {
                        ui.Text("Recent", role: .heading, fill)
                        ui.Button("Show all", icon: .history, role: .plain, size: .small) {
                            on press: session.recents()
                        }
                    }
                }
                for r in recent {
                    if let found = resource(r.resource) {
                        row(gap: .related, align: .center) {
                            if meta(found).row {
                                ui.DragSource(
                                    r.resource,
                                    title: r.title,
                                    opens_resource: true,
                                    fill,
                                ) {
                                    on activate: open(found)
                                    show(found, row: true)
                                }
                            } else {
                                let installed = device.apps.installed.find(
                                    a -> a.key == r.origin_app,
                                )
                                    ?? device.App(icon: "file")
                                ui.ListRow(
                                    r.title,
                                    secondary: r.app_title,
                                    item: r,
                                    icon: installed.icon,
                                    fill,
                                ) {
                                    on activate: open(found)
                                }
                            }
                            if roomy {
                                ui.Time(r.at, role: .caption, past: true, secondary: true)
                            } else {
                                ui.Button(
                                    "History",
                                    icon: .history,
                                    role: .plain,
                                    icon_only: true,
                                ) {
                                    on press: session.recents()
                                }
                            }
                        }
                    }
                }
            }
        }
        stack(gap: .tight) {
            ui.ListRow(
                "Connect an agent",
                secondary: if roomy and recent.is_empty() { "Give an agent a task" },
                icon: .bot,
                disclosure: true,
            ) {
                on activate: session.launchpad(card: "agent")
            }
            ui.ListRow(
                "Invite people",
                secondary: if roomy and recent.is_empty() { "Share the workspace" },
                icon: .user_plus,
                disclosure: true,
            ) {
                on activate: session.launchpad(card: "invite")
            }
            ui.ListRow(
                "Catch up",
                secondary: if roomy and recent.is_empty() { "Review recent changes" },
                icon: .history,
                disclosure: true,
            ) {
                on activate: session.launchpad(card: "activity")
            }
        }
        if not short {
            ui.KeyHints {
                ui.KeyHint(["Arrows"], "Move")
                ui.KeyHint(["Enter"], "Open")
                ui.KeyHint(["Super", "N"], "Every app")
            }
        }
    }
}

/// Leave enough height for a toolbar, a title and the document below.
/// On shorter screens the current row gets the whole band. Its windows
/// still pan horizontally, and each app owns its vertical scrolling.
view workspace_rows(a: Layout, workspace: Text, lists: Bool, shared: Text, compact: Bool) {
    let rows = rows_of(a, workspace)
    let assigned = rows.filter(r -> r.shown_on.any(output -> output == device.screen.output))
    let here = if assigned.is_empty() { rows } else { assigned }
    if compact or space.height < 24.0 * here.len().to_float() {
        if let held = here.find(r -> r.current) ?? here.first() {
            rows_of_the_shell(a, held, lists, shared, compact, fill)
        }
    } else {
        stack(gap: .group, fill) {
            for held in here {
                rows_of_the_shell(a, held, lists, shared, compact, fill(1))
            }
        }
    }
}

/// One row of the shell: the band across it, with its strips side by side along it, each the share
/// of the shell its width names, so two windows the shell holds stand side by side and each app
/// keeps its room (`row_window`). A row holding more windows than the shell shows scrolls along
/// it, as the chrome's own row does. A phone's output is too narrow for two
/// windows side by side, so there it shows the strip in front alone, filling the shell, as the
/// chrome's shell does.
///
/// A row is not named here: the strip a person is in is what the bar's strip pill says, and the
/// row itself carries no label of its own (docs/design-language.md, `BarChip`).
view rows_of_the_shell(a: Layout, held: LayoutRow, lists: Bool, shared: Text, compact: Bool) {
    let strips = strips_of(a, held.key)
    let front = strips.find(s -> s.key == strip_in_front(a)) ?? strips.last()
    stack(gap: .related, fill) {
        if compact {
            if let s = front {
                strip_window(a, s, lists, shared, fill(1))
            } else {
                ui.EmptyState("No window here yet", inline: true)
            }
        } else if strips.len() == 1 {
            // With no neighbour to pan to, leave the whole viewport to the app.
            if let only = front {
                row_window(a, only, lists, shared, fill)
            }
        } else if held.current {
            // The row in front is drawn at the pan the desktop presents beside the tree: what the
            // person's wheel or fingers ask of it goes out as the `pan` action, and the pan that
            // comes back draws the row there. One state, whichever moved it.
            scroll(axis: .horizontal, offset: held.pan, fill) {
                // The row fills the scroll's room, so its windows stand the height between the
                // bar and the dock, whatever the place in front draws.
                row_of_windows(a, held, strips, lists, shared, fill)
            }
        } else {
            // The front strip is kept in view: a person who moves between windows (a press on a
            // window, a key that brings another forward) is shown the strip they moved to, at
            // the pace the motion sets from their recent input, rather than left to pan for it.
            scroll(axis: .horizontal, keep: "front", fill) {
                row_of_windows(a, held, strips, lists, shared, fill)
            }
        }
    }
}

/// The windows of a row side by side, each the share of the row its width names, with each gap
/// after a window a drop target of its own: what a row in front holds, drawn at the desktop's
/// pan, and what a row that scrolls itself holds.
view row_of_windows(
    a: Layout,
    held: LayoutRow,
    strips: List<LayoutStrip>,
    lists: Bool,
    shared: Text,
) {
    // Each gap between two windows is a drop target of its own (`gap_here`), so a tab or a
    // window's bar carried into the row lands at that place in it: the row's own gap is the room
    // those targets take.
    row(gap: .none, align: .stretch, fill) {
        for s in strips {
            // A window takes the share its width names against the row's other windows, so a
            // carried edge is seen where the person put it, and never narrower than the least its
            // bar, its tabs and an app need: a row of more windows than that holds scrolls along
            // it.
            row_window(a, s, lists, shared, fill(strip_weight(s).to_float()), min: 44rem)
            // Only between two windows: the row's last window reaches the shell's edge, as its
            // first reaches the other.
            if strip_after(strips, s) != "" {
                gap_here(a, strips, s, min: 1.5rem, max: 1.5rem)
            }
        }
        if strips.is_empty() {
            ui.EmptyState("No window here yet", inline: true)
        }
    }
}

/// The strip after `s` in its row, by its key; empty while `s` is the row's last.
fn strip_after(strips: List<LayoutStrip>, s: LayoutStrip) -> Text {
    let at = strips.index_of(s) ?? 0
    if let next = strips.at(at + 1) { next.key } else { "" }
}

/// The gap after the window of `s`, a drop target of its own: a tab carried out of its bar and let
/// go here stands as a window of its own at this place in the row, before the window that followed
/// the gap. It takes the room the row's own gap took between two windows.
view gap_here(a: Layout, strips: List<LayoutStrip>, s: LayoutStrip) {
    if let next = strips.at((strips.index_of(s) ?? 0) + 1) {
        ui.DropTarget {
            on drop(target: host.Resource): drop_place_here(a, next, target)
            stack()
        }
    }
}

/// Drop the carried place in the gap: it stands as a window of its own at that place in the row,
/// before the window `next` that followed the gap, the tabs it leaves behind staying in their
/// window. One arranging action of the session's, so a press, a script and an agent move it the
/// same way.
action drop_place_here(a: Layout, next: LayoutStrip, target: host.Resource) (
    icon: .columns_2,
    label: "Move here",
) {
    // The place carried, and the place of the window that followed the gap, before which it
    // stands. A drop that names neither is still run: the session refuses it in words, so a drop
    // the person makes is never a silence that did nothing.
    let p = place_showing(target.id())
    let q = strip_place(a, next)
    let carried = if let p = p { the_place(p.key) } else { the_place("") }
    let before = if let q = q { the_place(q.key) } else { the_place("") }
    session.move(carried, row: the_row(next.row), strip: .none, before: before, window: true)
}

/// One strip's window as its row stands it: its share of the shell, the per-mille width the person
/// gave it (a usual window where it names none), so two windows the shell holds stand half each
/// and a lone window takes the room its neighbours left. Never narrower than 44rem — the room a
/// window's bar, its tabs and an app's own layout need — so a row of more windows than the shell
/// holds keeps their width and scrolls along it, as the chrome's own row does.
///
/// Every window in a row is resizable by its trailing edge, and the edge between two windows is
/// the leading window's trailing edge: the border a person drags is the one whose width the drag
/// changes, so no border belongs to two windows. The row's first window's leading edge is the
/// row's own start, which has nothing to give: it is no grip.
view row_window(a: Layout, s: LayoutStrip, lists: Bool, shared: Text) {
    if s.leaving {
        leaving_window(a, s)
    } else {
        standing_window(a, s, lists, shared != "" and shared == s.row, true)
    }
}

/// One strip: the window its places make, filling the room it is given. Its bar runs across its
/// top edge — the tabs of its places while it shows several, the place's own header while it
/// shows one — and the place in front fills everything under it. A strip holding nothing is an
/// empty window, saying so.
///
/// The style's own setting `strips_tabs` (`chrome.tl`) says whether a strip of several places
/// shows its tab bar: off, the place in front fills the window alone and the others stay a tab
/// of it in the document, reached by the window's menu, for a person who wants the room.
///
/// While it shows them, a strip of several places has tabs a person rearranges: choosing one
/// shows its place and brings the strip forward, a press on its close takes that place out of
/// the strip, a drag within the bar ranks it among the others, and a drag out of the bar lands it
/// on the window it is let go over, which takes it as its tab; let go where no window stands, it
/// gets a window of its own. Every one is an arranging action of the session's, so a press, a key
/// and an agent make the same change, attributed and undoable. A window's bar likewise carries
/// its place's document, so another window's bar takes it as a tab.
view strip_window(a: Layout, s: LayoutStrip, lists: Bool, shared: Text) {
    if s.leaving {
        leaving_window(a, s)
    } else {
        standing_window(a, s, lists, not s.floating and shared != "" and shared == s.row, false)
    }
}

/// A window whose place just left the layout: its frame stays where it stood and plays its
/// departure, back into the control the person opened it from. It takes nothing while it goes —
/// no press brings it forward, no tab names it and no drop lands on it — so the actions of a place
/// that has left the layout are never reachable.
view leaving_window(a: Layout, s: LayoutStrip) {
    let placed = places_of(a, s.key)
    let shown = placed.find(p -> p.key == s.active) ?? placed.first()
    if let p = shown {
        leaving_place(s, p)
    }
}

/// Hosted surfaces cannot take frame buttons into their own toolbars.
/// Keep a tiled row at a stable height as focus moves between its windows.
/// The top bar follows the focused window while the panes keep their actions.
fn shared_bar_strip(a: Layout, width: Float) -> Option<LayoutStrip> {
    let c = shell
    if width < 78.0
        or not on_primary()
        or shown_style() != "so.tilo.shell:strips"
        or bar_is_traditional(c)
        or c.editing != ""
        or c.tuned
        or device.continuity.offer != ""
        or not c.bar_shown
        or c.bar_edge != .top
        or c.bar_showing != .always
        or c.bar_fit != .full
        or device.overlays.ask != ""
        or not device.shares.sharing.is_empty()
        or not device.shares.starting.is_empty() {
        return .none
    }
    let front = strip_in_front(a)
    if let s = strips_here(a).find(x -> x.key == front and not x.floating) {
        let row = row_strips(a, s)
        if s.row != "" and row.all(x -> can_share_bar(a, x)) {
            return .some(s)
        }
    }
    .none
}

/// Tabs, inline views, a live share and an open field need their own row.
fn can_share_bar(a: Layout, s: LayoutStrip) -> Bool {
    let placed = places_of(a, s.key)
    if s.leaving or placed.len() != 1 {
        return false
    }
    if let p = placed.first(), w = shown_window(p) {
        return not p.leaving
            and w.bar == .none
            and not w.elsewhere
            and not w.as_page
            and not w.not_responding
            and w.ended == .none
            and w.bar_field == ""
            and (w.bar_location == "" or w.bar_location == w.title)
            and not composed(p)
    }
    false
}

/// A window that stands: its places, its bar and its content, drawn as the style shows a window.
view standing_window(a: Layout, s: LayoutStrip, lists: Bool, shared: Bool, resizable: Bool) {
    let in_front = s.key == strip_in_front(a)
    let placed = places_of(a, s.key)
    let chosen = placed.find(p -> p.key == s.active)
    let shown = chosen ?? placed.first()
    // A window with a window before it carries its leading edge too: the border between them is
    // the previous window's trailing edge, and it is that window's width the drag changes.
    let leads = if let _ = strip_lead(a, s) { true } else { false }
    // The row's first and last windows reach the display's edges: their corners there are square,
    // since a rounded corner at the screen bites a hole out of it.
    let trailing = strip_after(row_strips(a, s), s) == ""
    ui.DropTarget {
        on drop(target: host.Resource): tab_place_here(a, s, target)
        ui.WindowFrame(
            name: window_name(shown),
            glyph: window_glyph(shown),
            focused: in_front,
            bar_in_shell: shared,
            keep: if in_front { "front" } else { "" },
            lists_actions: lists_the_shown(shown),
            carries: place_bar(shown),
            resizable: resizable,
            narrowest: if resizable { .some(44.0 * space.rem) } else { .none },
            leads: leads,
            square_leading: not leads and not side_reserved(shell, .left, space.compact),
            square_trailing: trailing and not side_reserved(shell, .right, space.compact),
            control: s.control,
            fill,
        ) {
            // The control the person pressed for it: the window comes out of the dock icon or
            // the search row it was asked for from, on the shell's own clock, and goes back into
            // it when it closes. Empty for a window a shortcut or an agent asked for.
            // The narrowest a drag may leave it is the row's own floor, in the columns it draws
            // with: `44rem` where one rem is the text size the theme sets, never a guess at it.
            // A window edge carried and let go: one arranging action sets the share of its row it
            // takes, recorded and undoable, so a press, a script and an agent resize the same way.
            on resize(at: List<Int>): resize_strip(a, s, at)
            // A press on the window's bar brings it forward, the keyboard in it.
            on press: bring_forward(a, s)
            // A secondary press on the bar asks for the window's menu: the session presses the
            // "…" in this bar, so the press opens the one menu Super+F10 opens too.
            on menu(at: List<Int>): bar_menu(shown, at)
            // The window fills the room the drop target around it is given: the target only
            // takes what is dropped on it, and the window keeps the strip's whole height.
            controls: {
                // The window's own class, read where the strip is: the bar's view is laid in a
                // slot one control wide, whose space would fold the bar's controls on every
                // window.
                if not shared {
                    window_controls(s, shown, lists, space.compact)
                }
            }
            tabs: {
                // The bar's leading area: the window's own find while it is open, taking the
                // room the tabs have when they are not, else the tabs of its places, else a
                // hung window's warning and its answers where the bar has room for them.
                strip_bar(
                    a,
                    s,
                    shown,
                    in_front,
                    placed,
                    space.compact,
                    space.width_class == .expanded or space.width_class == .wide,
                )
            }
            body: {
                if let p = shown {
                    // What the tab in front shows, swapped whole when the person chooses another
                    // tab: the content they left stays drawn under the one that comes while it
                    // fades out, and is let go once the fade has played. A window's surface is a
                    // well, and a document its app's own view, so both swap.
                    ui.Swapped(shown: p.key, fill) {
                        // Its content in one layer: a window whose app stopped answering says so
                        // on the window itself, with the two ways out (keep waiting, or quit
                        // it). The card stands above the content, and a window that answers
                        // keeps its body the whole room.
                        layers(fill) {
                            let w = shown_window(p)
                            if let window = w {
                                if let _ = window.ended {
                                    // The app left this place and said why: the card says what
                                    // it says, with asking for the app again in this same place,
                                    // or dismissing it.
                                    crashed_card(window)
                                } else {
                                    place_content(p)
                                }
                            } else {
                                place_content(p)
                            }
                        }
                    }
                } else {
                    ui.EmptyState("Nothing here", inline: true)
                }
            }
        }
    }
}

/// The bar's leading area: a window whose app stopped answering and that stands alone in its
/// strip says so there, where its tab would stand; else the window's own find when it is open,
/// taking the room the tabs have when it is not; else the tabs of the strip's places. `roomy` is
/// whether the window is wide enough for the hang's two answers beside its name and its controls.
view strip_bar(
    a: Layout,
    s: LayoutStrip,
    shown: Option<LayoutPlace>,
    in_front: Bool,
    placed: List<LayoutPlace>,
    compact: Bool,
    roomy: Bool,
) {
    let tabbed = shell.strips_tabs and placed.len() > 1
    if let w = shown_window_of(shown) {
        if w.not_responding and not tabbed {
            // The card in the window's place stands under the app's own window, which keeps
            // drawing what it last drew: the bar a window alone wears is where the person sees
            // the hang. Its menu carries both answers at every width (`this_window_menu`).
            hung_bar(w, roomy)
        } else if not (w.elsewhere and w.as_page)
            and (w.bar_field == "find" or w.bar_field == "replace") {
            bar_search(w, compact)
        } else if tabbed {
            strip_tabs(a, s, in_front, placed)
        }
    } else if tabbed {
        strip_tabs(a, s, in_front, placed)
    }
}

/// The strip's places as its window's tabs: one window of one tab wears its tab too, the app's
/// glyph and name saying what the window shows, and another tab opening from the same bar.
view strip_tabs(a: Layout, s: LayoutStrip, in_front: Bool, placed: List<LayoutPlace>) {
    ui.TabStrip(place_in_front(s), group: s.key, focused: in_front) {
        on activate(p: session.Place): show_place(p)
        on close(p: session.Place): session.close(place: p)
        on reorder(p: session.Place, at: Int): reorder_place(a, s, p, at)
        on detach(p: session.Place): detach_place(p)
        on opened_by(p: session.Place): show_what_the_agent_did(p)
        for p in placed {
            if let w = shown_window(p) {
                // A window whose app stopped answering says so on its tab: the warning mark every
                // other surface of the shell uses leads the pill, the dot says it needs the
                // person, and a reader hears the hang in the tab's own name, whole however short
                // the pill is.
                let hang: Option<Text> = if w.not_responding {
                    .some(std.say("{place_own_title(p)}, not responding"))
                } else { .none }
                ui.TabItem(
                    the_place(p.key),
                    title: place_own_title(p),
                    name: hang,
                    icon: if w.not_responding { .triangle_alert } else { w.icon },
                    attention: w.attention or w.not_responding,
                    modified: w.modified,
                    busy: starting(w, p),
                ) {
                    // Who else is at the window now: their faces, in their presence colour, on
                    // its tab.
                    presence: {
                        for f in w.presence {
                            ui.TabFace(name: f.name, colour: f.colour)
                        }
                    }
                    // Who opened it, when someone else did: their face leads the tab's faces,
                    // and names them when pointed at; an agent's names its step too, and opens
                    // what it did.
                    author: {
                        if let a = w.author {
                            if let name = author_name(a) {
                                ui.TabAuthor(
                                    name,
                                    colour: a.colour,
                                    agent: a.kind == "agent",
                                    run: a.run,
                                    step: a.title,
                                )
                            }
                        }
                    }
                }
            } else if let q = a.queries.find(q -> q.key == p.key and q.text != "") {
                // A narrow pill must distinguish searches before it runs out of room.
                ui.TabItem(the_place(p.key), title: q.text, name: place_own_title(p))
            } else {
                ui.TabItem(the_place(p.key), title: place_own_title(p))
            }
        }
    }
}

/// The window the strip's place in front shows, when it shows one.
fn shown_window_of(shown: Option<LayoutPlace>) -> Option<device.Window> {
    if let p = shown { shown_window(p) }
}

/// The place a window's bar carries when the person picks it up: the place itself, by its own
/// address (`shell:place:<key>`), which is what a tab carries too. Every drop of a place is the
/// one lookup, whether it is let go on another window (which tabs it in) or in a gap of the row
/// (which stands it there), for a window standing in a row as for one floating over it. A window
/// with no place carries nothing, and its bar is no drag at all.
fn place_bar(shown: Option<LayoutPlace>) -> Text {
    if let p = shown { the_place(p.key).id() } else { "" }
}

/// The glyph a window's own bar stands before its name: the app's own, so a window whose content
/// has no header row of its own still says what it shows. An empty window wears the shell's own
/// window mark.
fn window_glyph(shown: Option<LayoutPlace>) -> Text {
    if let p = shown {
        if let w = shown_window(p) {
            return w.icon
        }
    }
    return "app-window"
}

/// Tab the place whose window's bar was dragged onto the strip `s` into that strip: a person drags
/// one window's bar onto another's to make its tabs, and the window's menu's "Move into … as a
/// tab" runs the same arranging action. The place lands after the strip's other tabs and comes to
/// the front of them, so the window shows what was dropped on it — one arranging action, which
/// Undo takes back in one step. A place already in this strip is only brought to the front, so
/// dropping a window on itself raises it rather than opening a second place, as one action too.
action tab_place_here(a: Layout, s: LayoutStrip, target: host.Resource) (
    icon: .columns_2,
    label: "Tab it here",
) {
    if let p = place_showing(target.id()) {
        if p.strip != s.key {
            session.move(
                the_place(p.key),
                row: the_row(s.row),
                strip: the_strip(s.key),
                before: .none,
            )
        } else {
            session.activate(place: the_place(p.key))
        }
    } else { bring_forward(a, s) }
}

/// The document key of the place a tab names: its resource id is `shell:place:<key>`, so the key is
/// the part after the last colon. What a tab's event carries, read back for the actions that move
/// and split places by their key.
fn place_key(place: session.Place) -> Text {
    place.id().split(":").last() ?? ""
}

/// Rank the place `place` at `at` among its strip's tabs: what dragging a pill within the
/// window's bar does, as the shell's own `move` with the place it goes before. The strip reports
/// the pill's place among the tabs with the moved pill taken out, so the tab it lands before is
/// that index of the others; the last place goes last.
action reorder_place(a: Layout, s: LayoutStrip, place: session.Place, at: Int) (
    icon: .arrow_up_down,
    label: "Rearrange",
) {
    let key = place_key(place)
    let placed = places_of(a, s.key)
    let rest = placed.filter(p -> p.key != key)
    if let b = rest.at(at) {
        session.move(
            the_place(key),
            row: the_row(s.row),
            strip: the_strip(s.key),
            before: the_place(b.key),
        )
    } else {
        session.move(the_place(key), row: the_row(s.row), strip: the_strip(s.key), before: .none)
    }
}

/// Give the place `place` a window of its own: what dragging a tab out of its window's bar does,
/// as the shell's own `split-right` for the window in front. The place stands in front of its new
/// window, and that window comes to the front of the shell.
action detach_place(place: session.Place) (icon: .columns_2, label: "Its own window") {
    session.split_right(tab: place_key(place))
}

/// A live view names its source even in a narrow frame where Leave is an icon.
fn window_name(shown: Option<LayoutPlace>) -> Text {
    if let w = shown_window_of(shown) {
        if w.elsewhere {
            if let live = watched_window(w) {
                if live.as_page {
                    if not live.pictured or live.waiting_for != "" {
                        return std.say("Connecting…")
                    }
                    if w.device_name != "" {
                        return std.say("Watching {w.device_name}")
                    }
                    return std.say("Watching live")
                }
            }
        }
    }
    if let p = shown { place_title(p) } else { "Empty strip" }
}

/// The place in front of `s`, as another strip's menu names it while it offers where a place
/// can join.
fn strip_place(a: Layout, s: LayoutStrip) -> Option<LayoutPlace> {
    let placed = places_of(a, s.key)
    let chosen = placed.find(p -> p.key == s.active)
    chosen ?? placed.first()
}

/// The resource of the place in front of `s`, as its tab names it: empty while the strip has no
/// place in front, which lights its first tab instead.
fn place_in_front(s: LayoutStrip) -> Option<session.Place> {
    if s.active != "" { the_place(s.active) }
}

/// What pressing the mark of the agent that opened the window at `place` shows: the history of
/// its workspace, where the agent's steps are, as the window's own History button shows it.
action show_what_the_agent_did(place: session.Place) (icon: .history, label: "What the agent did") {
    if let w = device.windows.all.find(w -> w.key == place_key(place)) {
        session.activity(workspace: w.workspace_key, view: "catch-up", author: .none)
    }
}

/// Shows the place `place` and brings its window forward with it, the keyboard in it: what
/// choosing a tab does, and the same arranging action a script or an agent runs.
action show_place(place: session.Place) {
    session.activate(place: place)
}

/// Brings the window of the strip `s` to the front, the keyboard in it: the session brings its
/// place in front forward, as it does for a press, a script or an agent alike. A strip with no
/// place has no window to bring.
action bring_forward(a: Layout, s: LayoutStrip) (icon: .app_window, label: "Bring to front") {
    if let p = strip_place(a, s) {
        session.activate(place: the_place(p.key))
    }
}

/// Ask for the menu of the window at `place` from a secondary press on its bar: the session
/// presses the window's own menu control, the same menu Super+F10 and the bar's "…" open.
action bar_menu(place: Option<LayoutPlace>, at: List<Int>) (
    icon: .more_horizontal,
    label: "This window",
) {
    if let p = place {
        if let w = shown_window(p) {
            session.window_menu(tab: w.key, anchor: bar_anchor(at))
        }
    }
}

/// Where a press on the bar `at` stands on the shell's whole layout: the frame's own logical
/// pixels plus the display the shell draws, so a menu on a second display opens where it was
/// pressed rather than on the first.
fn bar_anchor(at: List<Int>) -> Text {
    let screen = device.screen
    let x = (at.at(0) ?? 0) + screen.x
    let y = (at.at(1) ?? 0) + screen.y
    "{x},{y}"
}

/// A window's own controls, in the pill at the trailing end of its one bar: the window's menu and
/// then maximize or restore and close. Every row of the menu is one action of
/// the session's, so a press and an agent change the shell the same way, and none of them ever
/// asks for a bar of its own.
view window_controls(s: LayoutStrip, shown: Option<LayoutPlace>, listed: Bool, compact: Bool) {
    // The frame keeps three places. On a compact page keep Share or Leave beside
    // the window menu and Close. The menu already offers Fill the strip or Restore.
    // When a field replaces the menu, keep the separate sizing button.
    let current = shown_window_of(shown)
    let size_in_menu = if let w = current {
        compact and w.as_page and (w.elsewhere or w.bar_field == "")
    } else { false }
    row(gap: .tight, align: .center) {
        if let p = shown {
            if let w = current {
                // What the window's bar holds open, when its app or the person asked for it: the
                // name field, the location the app edits, or — shown where the tabs stand — the
                // window's search. Each stands in the bar, and the session's own verbs act on it.
                if w.elsewhere and w.as_page {
                    this_window_menu(w, shown, listed, not compact)
                } else if w.bar_field == "rename" {
                    bar_rename(w)
                } else if w.bar_field == "location" {
                    bar_location(w)
                } else if w.bar_field == "find" or w.bar_field == "replace" {
                    // A small page needs this space to close Find. An active
                    // share always keeps its own Stop control alongside it.
                    if not (compact and w.as_page) {
                        this_window_menu(w, shown, listed, not compact)
                    }
                } else {
                    this_window_menu(w, shown, listed, not compact)
                    // A narrow bar keeps the window's own way into History; its menu keeps the
                    // controls a narrow bar has no room for. What the app put in the bar is its
                    // own, and an app that stopped answering runs none of it: the room goes to
                    // the hang's badge and its two answers.
                    if compact {
                        history_button(w)
                    } else if not w.not_responding {
                        window_bar_actions(w, starting(w, p))
                    }
                }
            }
        }
        // The live view always keeps its way out, even on a narrow window.
        share_control(shown, compact)
        // The window's own controls are the size the frame's glass pill is laid out for
        // (`CONTROL_PX`): a regular face is wider than the pill, and its glyph lands outside it.
        // Honor the person's independent `shell.window_buttons` choice (`tilo`, `macos`,
        // `windows`, `frameless`).
        if shell.window_buttons == .macos {
            if let p = shown {
                ui.Button("Close", icon: .x, icon_only: true, role: .plain, size: .small) {
                    on press: session.close(place: the_place(p.key))
                }
            }
        }
        if shell.window_buttons != .frameless and not size_in_menu {
            if s.maximized {
                ui.Button(
                    "Restore",
                    icon: if shell.window_buttons == .windows { .copy } else { .minimize_2 },
                    icon_only: true,
                    role: .plain,
                    size: .small,
                ) {
                    on press: session.maximize_strip(strip: the_strip(s.key), on: false)
                }
            } else {
                ui.Button(
                    "Maximize",
                    icon: if shell.window_buttons == .windows { .square } else { .maximize_2 },
                    icon_only: true,
                    role: .plain,
                    size: .small,
                ) {
                    on press: session.maximize_strip(strip: the_strip(s.key), on: true)
                }
            }
        }
        if shell.window_buttons != .frameless and shell.window_buttons != .macos {
            if let p = shown {
                ui.Button("Close", icon: .x, icon_only: true, role: .plain, size: .small) {
                    on press: session.close(place: the_place(p.key))
                }
            }
        }
    }
}

/// The window the place `p` shows, as the session publishes its windows: a place and its window
/// share the tab's key, so a place's own controls offer the rows of the window it shows.
fn shown_window(p: LayoutPlace) -> Option<device.Window> {
    return device.windows.all.find(w -> w.key == p.key)
}

/// The chip that says who opened a window, with a live dot while they are here.
view author_chip(a: device.Author) {
    if let name = author_name(a) {
        ui.Chip(
            name,
            icon: if a.kind == "agent" { .bot } else { .user },
            tone: .neutral,
            max: 12rem,
        )
        if author_here(a) {
            ui.Badge(dot: true, tone: .success)
        }
    }
}

/// The name on the tab and in its bar. A member's key only identifies their row.
fn author_name(a: device.Author) -> Option<Text> {
    if a.name != "" and a.name != a.identity {
        return .some(a.name)
    }
    if let p = layout.people.find(p -> p.key == a.identity) {
        if p.name != "" and p.name != a.identity {
            return .some(p.name)
        }
    }
    if let person = face_of_person(a.identity) {
        let name = person.name() ?? ""
        if name != "" and name != a.identity {
            return .some(name)
        }
    }
    if a.kind == "agent" { std.say("Agent") }
}

/// Whether the member who opened the window is here now.
fn author_here(a: device.Author) -> Bool {
    return layout.people.any(p -> p.key == a.identity)
}

/// The parts a window's app declared for its bar, drawn in its own order before the shell's
/// controls. An action the bar is too narrow for folds into one menu, its menu items under it.
view window_bar_parts(w: device.Window, bar: device.Bar) {
    for a in bar.leading {
        bar_button(w, a)
    }
    if bar.back {
        ui.Button("Back in this window", icon: .arrow_left, icon_only: true, role: .plain) {
            on press: session.bar_back(tab: w.key)
        }
    }
    if bar.forward {
        ui.Button("Forward in this window", icon: .arrow_right, icon_only: true, role: .plain) {
            on press: session.bar_forward(tab: w.key)
        }
    }
    if bar.sidebar {
        ui.Button(
            "Sidebar",
            icon: .panel_left,
            icon_only: true,
            role: .plain,
            toggled: bar.sidebar_on,
        ) {
            on press: session.bar_sidebar(tab: w.key)
        }
    }
    for a in bar.actions.filter(a -> not a.menu and a.items.is_empty()) {
        bar_button(w, a)
    }
    if bar.actions.any(a -> a.menu or not a.items.is_empty()) {
        ui.MenuButton(
            "More actions of this window",
            icon: .more_horizontal,
            icon_only: true,
            role: .plain,
        ) {
            for a in bar.actions.filter(a -> a.menu and a.items.is_empty()) {
                bar_item(w, a)
            }
            for a in bar.actions.filter(a -> not a.items.is_empty()) {
                for b in a.items {
                    ui.MenuItem(
                        b.name,
                        icon: b.icon,
                        checked: b.on,
                        disabled: not b.enabled,
                        group: a.name,
                    ) {
                        on choose: session.bar_action(tab: w.key, id: b.id)
                    }
                }
            }
        }
    }
    if let v = bar.views {
        ui.MenuButton(
            v.name,
            icon: .chevron_down,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            for c in v.choices {
                ui.MenuItem(c.label, checked: c.id == v.chosen) {
                    on choose: session.bar_action(tab: w.key, id: c.id)
                }
            }
        }
    }
    // Routine status stays in the toolbar. Warnings that require attention
    // belong beside the content even when this toolbar folds away.
    if let n = bar.notice {
        if n.tone != "error" and n.tone != "warning" {
            ui.Badge(dot: true, tone: if n.tone == "success" { .success } else { .info })
            ui.Text(n.text, role: .caption, lines: 1, truncate, max: 24rem)
            for a in n.actions {
                ui.Button(a.name, icon: a.icon, role: .plain, size: .small) {
                    on press: session.bar_action(tab: w.key, id: a.id)
                }
            }
        }
    }
    if let r = bar.reactions {
        for p in r.pills {
            ui.Button("{p.emoji} {p.count}", role: .plain, size: .small, toggled: p.mine) {
                on press: session.bar_action(tab: w.key, id: p.action)
            }
        }
    }
}

/// The part of a window's bar that opens the history of what the window shows, as the app's window
/// names it.
fn window_history() -> Text {
    "tilo.window.history"
}

/// One control of a window's bar: its glyph alone, its name read on hover, and the mark a
/// toggle shows while it is on.
view bar_button(w: device.Window, a: device.BarAction) {
    ui.Button(
        a.name,
        icon: a.icon,
        icon_only: true,
        role: .plain,
        enabled: a.enabled,
        toggled: if a.toggles { a.on } else { .none },
        description: a.name,
    ) {
        on press: session.bar_action(tab: w.key, id: a.id)
    }
}

/// One row of a window's bar menu: an action its app offers, checked while its toggle is on.
view bar_item(w: device.Window, a: device.BarAction) {
    ui.MenuItem(a.name, icon: a.icon, checked: a.on, disabled: not a.enabled) {
        on choose: session.bar_action(tab: w.key, id: a.id)
    }
}

/// The field a window's bar holds open to name the tab: the person's own word for the window,
/// committed with Enter and left as it was with Escape.
view bar_rename(w: device.Window) {
    // A window's title, address and search drafts can all contain private text.
    // Keep each draft in this window.
    state typed: Text = w.title kept
    ui.TextInput(bind: typed, autofocus: true, placeholder: "Window name") {
        on submit: session.rename(tab: w.key, name: typed).then(session.close_bar_field(tab: w.key))
        on cancel: session.close_bar_field(tab: w.key)
    }
}

/// The field a window's bar holds open to edit the app's location (what the window shows, as its
/// app names it): committed with Enter, as the app's own Ctrl+L asks.
view bar_location(w: device.Window) {
    state typed: Text = w.bar_location kept
    ui.TextInput(bind: typed, autofocus: true, placeholder: "Enter location") {
        on submit: session.bar_commit(tab: w.key, text: typed)
        on cancel: session.close_bar_field(tab: w.key)
    }
}

/// The value at `key` of a find's state, and nothing for anything else.
fn find_field(found: json.Value, key: Text) -> Option<json.Value> {
    match found {
        .object(fields) => fields.get(key),
        .array(items) => .none,
        .string(text) => .none,
        .number(number) => .none,
        .bool(flag) => .none,
        .null => .none,
    }
}

/// The text at `key` of a find's state.
fn find_text(found: json.Value, key: Text) -> Text {
    match find_field(found, key) {
        .some(held) => match held {
            .object(fields) => "",
            .array(items) => "",
            .string(text) => text,
            .number(number) => "",
            .bool(flag) => "",
            .null => "",
        },
        .none => "",
    }
}

/// Whether `key` of a find's state holds `true`.
fn find_bool(found: json.Value, key: Text) -> Bool {
    match find_field(found, key) {
        .some(held) => match held {
            .object(fields) => false,
            .array(items) => false,
            .string(text) => false,
            .number(number) => false,
            .bool(flag) => flag,
            .null => false,
        },
        .none => false,
    }
}

/// The number at `key` of a find's state, as the count the bar writes.
fn find_number(found: json.Value, key: Text) -> Int {
    match find_field(found, key) {
        .some(held) => match held {
            .object(fields) => 0,
            .array(items) => 0,
            .string(text) => 0,
            .number(number) => number.to_int(),
            .bool(flag) => 0,
            .null => 0,
        },
        .none => 0,
    }
}

/// The options a find's state runs under.
fn find_options(found: json.Value) -> json.Value {
    return find_field(found, "options") ?? found
}

/// Where a window keeps its find: the document it shows and the window itself. Two windows of
/// one note find independently, and each reads only its own.
fn find_address(w: device.Window) -> Text {
    "{w.resource}@{w.key}"
}

/// The settled address of the find's action on the document the window shows.
fn find_target(w: device.Window) -> Text {
    "{w.app_key}/{w.resource}"
}

/// The window offers Find as soon as its content is visible. Only a search
/// the person actually ran has matches and options in their own record.
fn find_state(w: device.Window) -> Option<device.Find> {
    // A page handles Find through its own window, including on another device.
    if w.as_page {
        return .none
    }
    if let raw = state_shown(find_address(w), "find") {
        let kind = find_text(raw, "acts_on")
        if kind != "" {
            let options = find_options(raw)
            return .some(
                device.Find(
                    acts_on: kind,
                    current: find_number(raw, "current"),
                    total: find_number(raw, "total"),
                    replaces: find_bool(raw, "replaces"),
                    regex: find_bool(raw, "regex"),
                    hex: find_bool(raw, "hex"),
                    match_case: find_bool(options, "case"),
                    match_whole_word: find_bool(options, "whole"),
                    query: find_text(raw, "query"),
                ),
            )
        }
    }
    // A tilolang frame contributes its query or editor actions on the resource.
    // A widget's local filter alone does not publish those actions.
    if w.resource.starts_with("tl:{w.app_key}:") {
        if let offer = w.find {
            if offer.acts_on == "query" or offer.acts_on == "document" {
                return .some(offer)
            }
        }
    }
    return .none
}

/// One find call's arguments, as the app's own action takes them.
type FindAsk {
    query: Text
    options: Text
    window: Text
}

type StepAsk {
    forward: Bool
    window: Text
}

type WindowAsk {
    window: Text
}

type ReplaceAsk {
    with: Text
    window: Text
}

/// The field a window's bar holds open to search what the window shows, as its app's Ctrl+F (or
/// Ctrl+H, for replace) asks: what it found and the options it runs under reach the field from
/// the window's own find state, and every step is a call of the app's own find, whose search this
/// is. The widening steps hand the query to the system search, first over what the app holds and
/// then everywhere.
view bar_search(w: device.Window, compact: Bool) {
    state query: Text = if let f = find_state(w) { f.query } else { "" } kept
    if let f = find_state(w) {
        ui.FindControls(
            bind: query,
            placeholder: if w.bar_field == "replace" {
                "Search this window and replace"
            } else { "Search this window" },
            acts_on: f.acts_on,
            current: f.current,
            total: f.total,
            replaces: f.replaces,
            regex: f.regex,
            hex: f.hex,
            match_case: f.match_case,
            match_whole_word: f.match_whole_word,
            match_regex: f.match_regex,
            match_hex: f.match_hex,
            window: w.title,
            app: w.origin_app,
            replacing: w.bar_field == "replace",
        ) {
            // Every word reaches the window's app as it is typed, so what it shows narrows with
            // the search, and its count follows.
            on changed(text): find_call(
                w,
                query: text,
                case: f.match_case,
                whole: f.match_whole_word,
            )
            on submit(text): find_submit(w, text: text)
            on step(forward): find_step_call(w, forward: forward)
            on option(chosen): find_option(w, chosen, query, f.match_case, f.match_whole_word)
            // The replacement opens where the content allows one, as the bar's own Ctrl+H asks.
            on replace_open: session.bar_find(tab: w.key, replace: true)
            on replace(text): find_replace(w, with: text, all: false)
            on replace_all(text): find_replace(w, with: text, all: true)
            on widen(reach): find_widen(w, reach: reach, text: query)
            // Find again while the field holds the keys is the step after this view: the app's
            // own search over what is typed.
            on find_chord: find_widen(w, reach: "app", text: query)
            on close: find_close(w)
        }
    } else {
        // A page receives the query in its own window and draws the match controls.
        // Other apps without a document find still use the system's scoped search.
        row(gap: .tight, align: .center) {
            if w.as_page {
                ui.TextInput(
                    bind: query,
                    autofocus: true,
                    placeholder: if compact { "Find" } else { "Find on page" },
                    max: if compact { 7rem } else { 16rem },
                    name: "Search",
                ) {
                    on changed(text): session.bar_search(tab: w.key, query: text)
                    on cancel: set(query, "").then(session.bar_search_close(tab: w.key))
                }
            } else {
                ui.TextInput(
                    bind: query,
                    autofocus: true,
                    placeholder: "Search this window",
                    name: "Search",
                ) {
                    on changed(text): session.search(query: text, scope: "app", app: w.app_key)
                    on cancel: find_close(w)
                }
            }
            ui.Button("Close the search", icon: .x, icon_only: true, role: .plain) {
                on press: if w.as_page {
                    set(query, "").then(session.bar_search_close(tab: w.key))
                } else { find_close(w) }
            }
        }
    }
}

/// How the options a find runs under read as JSON, as the app's find takes them.
fn options_json(case: Bool, whole: Bool) -> Text {
    return json.encode(FindOptionsText(case: case, whole: whole))
}

/// The options a find runs under, as the app reads them.
type FindOptionsText {
    case: Bool
    whole: Bool
}

/// Find `query` in the document the window shows, how `case` and `whole` say, and keep the
/// answer in the window's own find.
action find_call(w: device.Window, query: Text, case: Bool, whole: Bool) {
    let ask = FindAsk(query: query, options: options_json(case, whole), window: w.key)
    match json.parse(json.encode(ask)) {
        .ok(value) => {
            let _ = try_call(find_target(w), "find", value)
        }
        .err(_) => {}
    }
}

/// Turn one of the find's options, matching case or whole words, and ask the app again with the
/// person's query: the answer carries the options the menu shows chosen.
action find_option(w: device.Window, chosen: Text, query: Text, case: Bool, whole: Bool) {
    if chosen == "case" {
        find_call(w, query: query, case: not case, whole: whole)
    } else if chosen == "whole" {
        find_call(w, query: query, case: case, whole: not whole)
    } else {
        // A choice this find runs no differently (an ability its content does not offer) keeps
        // the options it has.
        find_call(w, query: query, case: case, whole: whole)
    }
}

/// Step the window's find to the next match, or the one before.
action find_step_call(w: device.Window, forward: Bool) {
    let ask = StepAsk(forward: forward, window: w.key)
    match json.parse(json.encode(ask)) {
        .ok(value) => {
            let _ = try_call(find_target(w), "find_step", value)
        }
        .err(_) => {}
    }
}

/// Replace the match the window's find stands on, or every match, with `with`.
action find_replace(w: device.Window, with: Text, all: Bool) {
    let ask = ReplaceAsk(with: with, window: w.key)
    let verb = if all { "replace_all" } else { "replace" }
    match json.parse(json.encode(ask)) {
        .ok(value) => {
            let _ = try_call(find_target(w), verb, value)
        }
        .err(_) => {}
    }
}

/// Close the window's find and the bar's field with it.
action find_close(w: device.Window) {
    let ask = WindowAsk(window: w.key)
    match json.parse(json.encode(ask)) {
        .ok(value) => {
            let _ = try_call(find_target(w), "find_close", value)
        }
        .err(_) => {}
    }
    session.close_bar_field(tab: w.key)
}

/// What Enter in a window's find asks: the next match while a document has them, else the app's
/// own search over what is typed.
action find_submit(w: device.Window, text: Text) {
    if let f = find_state(w) {
        if f.acts_on == "document" and f.total > 0 {
            find_step_call(w, forward: true)
        } else { find_widen(w, reach: "app", text: text) }
    } else { find_widen(w, reach: "app", text: text) }
}

/// Widen a window's find, taking what is typed with it: over everything its app holds (`app`), or
/// over everything (`everywhere`), through the system search the shell opens for that scope. The
/// bar's field closes with it.
action find_widen(w: device.Window, reach: Text, text: Text) {
    if reach == "window" {
        session.search(
            query: text,
            scope: "window",
            app: w.app_key,
            resource: w.resource,
            label: w.title,
        )
    } else if reach == "app" {
        session.search(query: text, scope: "app", app: w.app_key)
    } else {
        session.search(query: text, scope: "everywhere")
    }
    find_close(w)
}

/// The window bar's search control: the window's own find expands the bar's field where its app
/// has something to find in place, and elsewhere it opens the system search narrowed to the app.
action find_in_window(w: device.Window) {
    let finds = if let f = find_state(w) { f.acts_on != "nothing" } else { false }
    if w.as_page or finds {
        session.bar_find(tab: w.key)
    } else {
        session.search(scope: "app", app: w.app_key)
    }
}

/// A window with history opens it in place. Otherwise show its workspace's activity.
action show_window_history(w: device.Window) {
    if w.history {
        session.bar_action(tab: w.key, id: window_history())
    } else {
        session.activity(workspace: w.workspace_key, view: "catch-up", author: .none)
    }
}

/// The local tab is the place a viewer watches. A second local view of the same app
/// has its own key and must keep its own controls.
fn watched_window(w: device.Window) -> Option<device.WatchedWindow> {
    device.shares.watching.find(x -> x.shown_in == w.key and x.workspace == w.workspace_key)
}

/// A page's host decides when to start and stop sharing. Each viewer can leave independently.
/// The live view is read-only, so the controls that would drive a shared program do not apply.
view share_control(shown: Option<LayoutPlace>, compact: Bool) {
    if let w = shown_window_of(shown) {
        if w.elsewhere {
            if watched_window(w)?.as_page ?? false {
                ui.Button(
                    "Leave live view",
                    icon: .eye_off,
                    icon_only: compact,
                    role: .plain,
                    size: .small,
                ) {
                    on press: device.unwatch(device.shares, tab: w.key, workspace: w.workspace_key)
                }
            }
        } else if let shared = device.shares.sharing.find(
                x -> x.tab == w.key and x.workspace == w.workspace_key,
            ) {
            if shared.opened_from != "" {
                if not compact {
                    ui.Chip(std.say("Opened from {shared.opened_from}"), icon: .monitor)
                }
                ui.Button("Close", icon: .x, role: .plain, size: .small, icon_only: compact) {
                    on press: device.close(device.shares, tab: w.key)
                }
            } else {
                shared_menu(shared, w, compact)
            }
        } else if let pending = device.shares.starting.find(
                x -> x.tab == w.key and x.workspace == w.workspace_key,
            ) {
            ui.MenuButton(
                "Starting share…",
                icon: .screen_share,
                icon_only: compact,
                role: .plain,
            ) {
                if pending.waiting_for != "" {
                    ui.MenuItem(pending.waiting_for, disabled: true)
                }
                stop_sharing(w.key, "")
            }
        } else if w.as_page and w.preview == "live" and (not compact or w.bar_field == "") {
            ui.PopoverButton("Share this window", icon: .share, icon_only: true, trailing: true) {
                stack(gap: .related, max: 24rem) {
                    ui.Text("Share this window", role: .subheading)
                    ui.Text(
                        "Workspace members can follow this page as you browse. Only you can click or type.",
                        secondary: true,
                    )
                    ui.Text(
                        "Text and form entries are visible. Only recognized sensitive fields are masked.",
                        secondary: true,
                    )
                    ui.Button("Share live with workspace", icon: .screen_share, role: .primary) {
                        on press: device.share(device.shares, tab: w.key)
                    }
                }
            }
        } else if not compact and not w.as_page and w.preview != "withheld" {
            ui.Button("Share this window", icon: .eye, icon_only: true, role: .plain) {
                on press: device.share(device.shares, tab: w.key)
            }
        }
    }
}

/// A share may be stopped even while its first frame is on the way.
view stop_sharing(tab: Text, shown: Text) {
    ui.MenuItem(
        if shown != "" { std.say("Stop sharing {shown}") } else { "Stop sharing" },
        icon: .eye_off,
        destructive: true,
    ) {
        on choose: device.stop(device.shares, tab: tab)
    }
}

/// A device asking to watch only counts as watching once the window is going out.
view shared_menu(shared: device.SharedWindow, w: device.Window, compact: Bool) {
    let watching = shared.viewers.len()
    let page = shared.as_page or w.as_page
    let status = if watching == 0 {
        std.say("Shared with the workspace")
    } else if shared.streaming {
        std.say("Shared, {watching} watching")
    } else { std.say("Shared, {watching} waiting") }
    ui.MenuButton(status, icon: .screen_share, icon_only: compact, role: .plain) {
        if compact {
            ui.MenuItem(status, disabled: true)
        }
        if shared.waiting_for != "" {
            ui.MenuItem(shared.waiting_for, disabled: true)
        } else if page {
            ui.MenuItem("View only", disabled: true)
        }
        stop_sharing(w.key, "")
        if not page {
            if shared.input_allowed {
                ui.MenuItem("Stop letting them control it", icon: .mouse_pointer_2) {
                    on choose: device.allow_remote_input(device.shares, tab: w.key, on: false)
                }
            } else {
                ui.MenuItem("Let them control it", icon: .mouse_pointer_2) {
                    on choose: device.allow_remote_input(device.shares, tab: w.key, on: true)
                }
            }
        }
    }
}

/// Whether the place `p` waits for its window `w` to show: its app is starting and the place shows
/// the well its window comes in. A place that draws its resource's view itself has nothing to
/// wait for, whether or not an app window for it ever comes.
fn starting(w: device.Window, p: LayoutPlace) -> Bool {
    w.busy and not composed(p)
}

/// The window's own way into History, as its bar draws it at every width: the history of what the
/// window shows where its app offers one, else its workspace's catch-up.
view history_button(w: device.Window) {
    ui.Button("History of this window", icon: .history, icon_only: true, role: .plain) {
        on press: show_window_history(w)
    }
}

/// Whether the window's bar has a Share control its menu should not repeat: a window the workspace
/// can follow, which nothing already shares, starts sharing or watches.
fn can_share(w: device.Window) -> Bool {
    if w.elsewhere or w.preview == "withheld" {
        return false
    }
    if let _ = device.shares.sharing.find(x -> x.tab == w.key and x.workspace == w.workspace_key) {
        return false
    }
    if let _ = device.shares.starting.find(x -> x.tab == w.key and x.workspace == w.workspace_key) {
        return false
    }
    true
}

/// What a window's bar carries beside its tab, as the desktop's window bar does: another tab of
/// the same app, the window's own search, and the way back and forward through what it showed.
/// Each is one session action, so a press, a key and an agent move the window the same way.
/// `waits` is whether the place waits for its window to show ([`starting`]).
view window_bar_actions(w: device.Window, waits: Bool) {
    // Where the window is, when its app names a place where that is not already its title: a
    // folder's path, the note it shows. The old bar read it beside the window's name, and a
    // person sees where they are without opening the field that edits it.
    if not w.as_page and w.bar_location != "" and w.bar_location != w.title {
        ui.Text(w.bar_location, role: .caption, secondary: true, lines: 1, truncate)
    }
    // What its app is doing: a turning mark while the window the place shows has not shown yet,
    // a dot while it waits for the person, and the mark of changes it has not saved.
    if waits {
        ui.Spinner("Starting {w.title}", beside: .caption)
    }
    if w.attention {
        ui.Badge(dot: true, tone: .info)
    }
    if w.modified {
        ui.Badge(dot: true, tone: .warning)
    }
    // Whose hands opened the window, person or agent, with the live presence of whoever is here:
    // whose window it is, never who may close it.
    // An agent's face stands on its tab, where the strip is drawn, with its step and its run.
    if let a = w.author {
        if a.kind != "agent" or not shell.strips_tabs {
            author_chip(a)
        }
    }
    // What the window's app puts in its bar, before the shell's own controls: its leading
    // controls, its way back and forward, its sidebar, its actions and views, a line it says to
    // the person, and the reactions to what it shows. Every press is the app's own action, sent
    // back to it by the session.
    if let bar = w.bar {
        window_bar_parts(w, bar)
    }
    if w.opens_tabs and not w.elsewhere {
        ui.Button("New tab of this window", icon: .plus, icon_only: true, role: .plain) {
            on press: session.open_app(app: w.app_key, beside: w.key)
        }
    }
    // A web page already shows its own navigation. Window commands remain together in
    // its menu so a Back arrow in the page always means the previous web page.
    if not w.as_page {
        ui.Button("Search this window", icon: .search, icon_only: true, role: .plain) {
            on press: find_in_window(w)
        }
        history_button(w)
        ui.Button("Back in this window", icon: .arrow_left, icon_only: true, role: .plain) {
            on press: session.history(tab: w.key, target: "back")
        }
        ui.Button("Forward in this window", icon: .arrow_right, icon_only: true, role: .plain) {
            on press: session.history(tab: w.key, target: "forward")
        }
    }
}

/// Whether the window's own bar names the resource its place shows, so the host fills its one
/// menu with that resource's actions. The frame is told this (`ui.WindowFrame(lists_actions:)`),
/// so the app's own header keeps its title and the shell's controls alone and every action
/// stands once, in the one list the person reaches.
fn lists_the_place(p: LayoutPlace) -> Bool {
    if let r = placed_resource(p.resource) { true } else { false }
}

/// [`lists_the_place`] for a window that may show nothing: a strip holding no place lists none.
fn lists_the_shown(p: Option<LayoutPlace>) -> Bool {
    if let shown = p { lists_the_place(shown) } else { false }
}

/// The resource whose published actions the window's one menu lists, for the host to fill from
/// the declarations: the document the place shows, and no resource where another bar already names
/// it for the window in front (`listed`, the traditional desktop's `action_bar`). A place that
/// shows no document this store holds (a foreign window) offers none, and its menu keeps the
/// shell's own commands alone.
fn menu_resource(p: LayoutPlace, listed: Bool) -> Option<host.Resource> {
    if not listed { placed_resource(p.resource) }
}

/// A place's own controls: its window's menu, its pinned mark, its pin, and its close. Outside
/// the well, so a press there is the shell's and one on the well is the app's. The canvas's
/// framed places carry these alone: they are not a strip's window, so its width and its way to
/// the front are not theirs.
view place_controls(a: Layout, p: LayoutPlace, listed: Bool) {
    row(gap: .tight, align: .center) {
        share_control(.some(p), true)
        ui.MenuButton(
            "This window",
            icon: .more_horizontal,
            icon_only: true,
            role: .plain,
            target: menu_resource(p, listed),
        ) {
            if a.rows.len() > 1 {
                for r in a.rows {
                    if r.key != strip_row(a, p.strip) {
                        ui.MenuItem(r.name) {
                            on choose: session.move(the_place(p.key), row: the_row(r.key))
                        }
                    }
                }
            }
        }
        if p.pinned {
            ui.Button("Pin place", icon: .pin, icon_only: true, toggled: true, role: .plain) {
                on press: session.pin(place: the_place(p.key), pinned: false)
            }
        } else {
            ui.Button("Pin place", icon: .pin, icon_only: true, role: .plain) {
                on press: session.pin(place: the_place(p.key), pinned: true)
            }
        }
        ui.Button("Close", icon: .x, icon_only: true, role: .plain) {
            on press: session.close(place: the_place(p.key))
        }
    }
}

/// A place's body: its resource drawn inline through the view it names, as its own app's code
/// (shell.md §8, "The canvas composes views"), or the well the app's window shows in when there
/// is no resource here to draw (a terminal, a legacy window), filling the room it is given. The
/// shell never draws a place's content itself; the pin, close and move controls are the frame's
/// chrome, outside it (`place_controls`).
///
/// Every style draws a place through this one view — a strip's body, a framed canvas pin, a
/// frameless place on the canvas — so a place looks the same whichever style shows it.
view place_content(p: LayoutPlace) {
    place_view(p, fill)
}

/// A place's content: its resource drawn inline through the view it names, as its own app's code
/// (shell.md §8, "The canvas composes views"), or the well the app's window shows in when there
/// is no resource here to draw (a terminal, a legacy window). The window's controls are the
/// frame's, in its one bar, outside it.
///
/// The window the place shows says where it stands: a window that runs on another device shows
/// its notice instead of an empty well, and one whose app stopped answering keeps its content
/// under the hung card, so the person answers the app where they are working.
///
/// Everyone else working in the window points over it, whatever the roster shows (`pointers_over`,
/// `people.tl`).
view place_view(p: LayoutPlace) {
    layers(fill) {
        place_shown(p, fill)
        pointers_over(p.key, place_title(p))
    }
}

/// What a place shows, before anyone's pointer over it.
view place_shown(p: LayoutPlace) {
    if let w = shown_window(p) {
        if w.elsewhere {
            window_elsewhere(w)
        } else if w.not_responding {
            layers(fill) {
                place_body(p, fill)
                hung_card(w)
                asked_over(w)
            }
        } else if not asked_in(w).is_empty() {
            layers(fill) {
                place_body(p, fill)
                asked_over(w)
            }
        } else {
            // Keep the editor mounted and its toolbar against the window
            // controls. Recovery actions stay at the foot of this document.
            stack(gap: .none, fill) {
                place_body(p, fill)
                if let bar = w.bar, n = bar.notice {
                    if n.tone == "error" or n.tone == "warning" {
                        row(padding: .related, gap: .related, align: .center) {
                            ui.Icon(
                                .triangle_alert,
                                tone: if n.tone == "error" { .danger } else { .warning },
                            )
                            ui.Text(n.text, role: .caption, lines: 2, truncate, fill)
                            for a in n.actions {
                                ui.Button(
                                    a.name,
                                    icon: a.icon,
                                    size: .small,
                                    enabled: a.enabled,
                                    description: n.text,
                                ) {
                                    on press: session.bar_action(tab: w.key, id: a.id)
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        place_body(p)
    }
}

/// What a place draws when its window is this device's: its resource through its view, or the well
/// the window shows in.
view place_body(p: LayoutPlace) {
    if let q = query_of(p.key) {
        query_view(q, p)
    } else if let r = placed_resource(p.resource) {
        if p.shown_as != "" or meta(r).opens {
            show(r, view: p.shown_as, fill)
        } else {
            ui.WindowWell(place: p.key, fill)
        }
    } else {
        ui.WindowWell(place: p.key, fill)
    }
}

/// The query the place `key` shows, while its app answers it; `.none` for a place showing a
/// resource (shell.md §8, "Finding what to place").
fn query_of(key: Text) -> Option<LayoutQuery> {
    let a = root Layout
    a.queries.find(q -> q.key == key)
}

/// A place's body while it shows a query (shell.md §8): what the person searched for and where,
/// the rows it found (each a press that places that match in this same place), and what became
/// of it — still searching, nothing matched (with Retry), or the app's reason (with Retry).
view query_view(q: LayoutQuery, p: LayoutPlace) {
    let heading = query_heading(q)
    stack(padding: .section, gap: .related, fill) {
        ui.Text(heading, role: .heading, lines: 2, truncate)
        if q.state == "searching" {
            ui.ProgressBar()
        } else if q.state == "failed" or q.state == "none" {
            stack(gap: .related) {
                ui.Text(if q.state == "failed" { q.reason } else { "Nothing matched {q.text}" })
                ui.Button("Retry", icon: .refresh) {
                    on press: query_retry(p.key)
                }
            }
        } else {
            ui.VirtualList(name: heading, open_on_press: true, fill) {
                on activate(m: LayoutRef): choose_match(p.key, m)
                for m in refs_of(q.key) {
                    ui.ListItem(item: m) {
                        if let r = resource(m.address) {
                            if meta(r).row {
                                show(r, row: true)
                            } else {
                                ui.ListRow(title: m.title, icon: .file)
                            }
                        } else {
                            ui.ListRow(title: m.title, secondary: "Unavailable", icon: .file)
                        }
                    }
                }
            }
        }
    }
}

action choose_match(place: Text, match_ref: LayoutRef) {
    if let r = resource(match_ref.address) { query_show(place, r) }
}

/// The resources the query `key` found, in the order the app answered them.
fn refs_of(key: Text) -> List<LayoutRef> {
    let a = root Layout
    a.refs.filter(r -> r.query == key)
}

/// Keep package identifiers out of the search heading.
fn query_heading(q: LayoutQuery) -> Text {
    if q.state == "searching" { "Looking for {q.text}…" } else { "Results for {q.text}" }
}

/// The row the strip `strip` stands in, by the place it holds.
fn strip_row(a: Layout, strip: Text) -> Text {
    a.strips.find(s -> s.key == strip)?.row ?? ""
}

/// The chord the person's shortcut table puts on `id`, in the keyboard's own legends: what a
/// menu row shows at its end. A row no shortcut runs says nothing.
fn menu_chord(id: Text) -> Text {
    if let binding = prefs.shortcuts_table.bindings.find(b -> b.id == id) {
        binding.chord
    } else { "" }
}

/// The window menu: everything the person can do to one window, in the one menu its bar carries
/// and the overview's cards carry too. Every row is a session action (`so.tilo.session`), so a
/// press, a script and an agent do the same thing and each change is attributed and undoable.
///
/// The rows follow the window: a window covering its display offers it back, one filling its
/// strip offers the strip back instead, the widest window cannot be widened and says so, a window
/// someone else holds can be neither named nor closed, and a window of one tab offers no split.
/// A place the window cannot go is not offered at all: no row for a choice that cannot be made.
///
/// The rows stand in runs of what they do to the window, a rule between one run and the next:
/// what it covers and fills, the share of its strip it takes, where it goes, what it shows
/// (another tab, its name, a split, its pin), stopping its app's control of the desktop, and
/// closing it.
/// `bar` is whether the caller's bar draws the window's own controls; a narrow bar and a card
/// have no bar, so the menu keeps what the bar leaves out.
view this_window_menu(w: device.Window, place: Option<LayoutPlace>, listed: Bool, bar: Bool) {
    ui.MenuButton(
        "This window",
        icon: if w.as_page { .app_window } else { .more_horizontal },
        icon_only: true,
        role: .plain,
        target: if let p = place { menu_resource(p, listed) },
    ) {
        // The app stopped answering: the two ways out stand here at every width, so they never
        // depend on the room the bar has beside its mark. A wide bar also shows them as buttons;
        // this menu is the path that is always reachable.
        if w.not_responding {
            ui.MenuItem("Wait", icon: .hourglass) {
                on choose: session.wait_window(window(w))
            }
            ui.MenuItem("Force quit", icon: .power, destructive: true) {
                on choose: session.force_quit_app(window(w))
            }
            ui.MenuSeparator()
        }
        // A web page has a More button of its own, just below the window controls.
        if w.as_page and not w.elsewhere {
            ui.MenuItem("Search this window", icon: .search) {
                on choose: find_in_window(w)
            }
            ui.MenuItem("History of this window", icon: .history, group: "Window history") {
                on choose: show_window_history(w)
            }
            ui.MenuItem("Back in this window", icon: .arrow_left, group: "Window history") {
                on choose: session.history(tab: w.key, target: "back")
            }
            ui.MenuItem("Forward in this window", icon: .arrow_right, group: "Window history") {
                on choose: session.history(tab: w.key, target: "forward")
            }
            ui.MenuSeparator()
        }
        // A narrow bar folds the window's own controls away: the menu keeps the ones a person
        // still reaches for, Search and Share, so neither leaves the window with the room.
        if not bar and not w.as_page and not w.elsewhere {
            ui.MenuItem("Search this window", icon: .search) {
                on choose: find_in_window(w)
            }
            if can_share(w) {
                ui.MenuItem("Share this window", icon: .share) {
                    on choose: device.share(device.shares, tab: w.key)
                }
            }
        }
        ui.MenuItem(
            "Reveal",
            icon: .corner_up_right,
            disabled: w.focused,
            description: "It is in front already",
        ) {
            on choose: session.focus(window(w))
        }
        if w.fullscreen {
            ui.MenuItem(
                "Exit full screen",
                icon: .minimize_2,
                key: menu_chord("toggle-fullscreen"),
            ) {
                on choose: session.fullscreen(group: w.group_key, on: false)
            }
        } else {
            ui.MenuItem("Full screen", icon: .monitor, key: menu_chord("toggle-fullscreen")) {
                on choose: session.fullscreen(group: w.group_key, on: true)
            }
        }
        if strip_maximized(w) {
            ui.MenuItem("Restore", icon: .minimize_2, key: menu_chord("restore-window")) {
                on choose: session.maximize_strip(strip: the_strip(layout_strip(w)), on: false)
            }
        } else {
            ui.MenuItem("Fill the strip", icon: .maximize_2, key: menu_chord("maximize-window")) {
                on choose: session.maximize_strip(strip: the_strip(layout_strip(w)), on: true)
            }
        }
        if w.floating {
            ui.MenuItem("Snap back", icon: .layout_grid, key: menu_chord("toggle-float")) {
                on choose: session.float(group: w.group_key, on: false)
            }
        } else {
            ui.MenuItem("Float this window", icon: .layers, key: menu_chord("toggle-float")) {
                on choose: session.float(group: w.group_key, on: true)
            }
        }
        ui.MenuSeparator()
        // The share of its strip the window takes, and the steps between the shares. A window at
        // the widest or the narrowest says so rather than stepping past.
        ui.MenuItem("Half the strip", checked: strip_width(w) == 500) {
            on choose: session.resize(the_strip(layout_strip(w)), permille: 500)
        }
        ui.MenuItem("Narrow", checked: strip_width(w) == 333) {
            on choose: session.resize(the_strip(layout_strip(w)), permille: 333)
        }
        ui.MenuItem("Normal", checked: strip_width(w) == 667) {
            on choose: session.resize(the_strip(layout_strip(w)), permille: 667)
        }
        ui.MenuItem("Wide", checked: strip_width(w) == 1000) {
            on choose: session.resize(the_strip(layout_strip(w)), permille: 1000)
        }
        ui.MenuItem("Every window the same") {
            on choose: equal_widths(w)
        }
        ui.MenuItem(
            "Wider",
            disabled: strip_width(w) >= 1000,
            description: "As wide as it gets",
            key: menu_chord("resize-wider"),
        ) {
            on choose: session.resize(
                the_strip(layout_strip(w)),
                permille: wider_than(strip_width(w)),
            )
        }
        ui.MenuItem(
            "Narrower",
            disabled: strip_width(w) <= 333,
            description: "As narrow as it gets",
            key: menu_chord("resize-narrower"),
        ) {
            on choose: session.resize(
                the_strip(layout_strip(w)),
                permille: narrower_than(strip_width(w)),
            )
        }
        ui.MenuSeparator()
        // One place along its strip, where there is a place to go.
        if let b = group_before(w) {
            ui.MenuItem("Move left", icon: .arrow_left, key: menu_chord("move-group-left")) {
                on choose: move_before(w, b.group_key)
            }
        }
        if group_after(w) != .none {
            ui.MenuItem("Move right", icon: .arrow_right, key: menu_chord("move-group-right")) {
                on choose: move_right(w)
            }
        }
        // Into another window of its workspace, as a tab of it: the window is a group of the
        // band they share.
        for s in layout.strips.filter(s -> s.workspace == w.workspace_key and s.key != w.group_key) {
            ui.MenuItem("Move into {menu_strip_name(s.key)} as a tab") {
                on choose: session.move_tab(
                    keep: false,
                    tab: w.key,
                    group: s.key,
                    strip: .none,
                    workspace: .none,
                    display: .none,
                )
            }
        }
        for o in layout.workspaces.filter(o -> o.key != w.workspace_key) {
            ui.MenuItem("Move to {o.name}") {
                on choose: session.move_tab(
                    keep: false,
                    tab: w.key,
                    workspace: o.key,
                    strip: .none,
                    display: .none,
                )
            }
        }
        for d in device.windows.displays {
            if d.id != w.display_id {
                ui.MenuItem("Display {d.number}") {
                    on choose: session.move_tab(
                        keep: false,
                        tab: w.key,
                        display: "{d.id}",
                        strip: .none,
                        workspace: .none,
                    )
                }
            }
        }
        for r in layout.rows.filter(r -> r.workspace == w.workspace_key and r.key != row_of(w)) {
            ui.MenuItem("Move to {r.name}") {
                on choose: session.move(the_place(w.key), row: the_row(r.key))
            }
        }
        // A window sharing its band with another moves into a strip of its own, leaving the band
        // it was in to the others.
        if groups_in_band(w) > 1 {
            ui.MenuItem("Move to a new strip", icon: .arrow_up_down) {
                on choose: session.move_to_new_strip(tab: w.key)
            }
        }
        ui.MenuSeparator()
        // What the window shows and what it is called.
        if w.opens_tabs and not w.elsewhere {
            ui.MenuItem("New tab of this app", icon: .plus) {
                on choose: session.open_app(app: w.app_key, beside: w.key)
            }
        }
        if w.renameable and not w.elsewhere {
            ui.MenuItem("Rename", icon: .pencil) {
                on choose: session.rename_in_bar(tab: w.key)
            }
        }
        if tabs_in_group(w) > 1 {
            ui.MenuItem("Split right", icon: .columns_2, key: menu_chord("detach-tab")) {
                on choose: session.split_right(tab: w.key)
            }
            ui.MenuItem("New group", icon: .app_window) {
                on choose: session.new_group(tab: w.key)
            }
        }
        if pinned(w) {
            ui.MenuItem("Unpin window", icon: .pin, checked: true) {
                on choose: session.pin(place: the_place(w.key), pinned: false)
            }
        } else {
            ui.MenuItem("Pin window", icon: .pin) {
                on choose: session.pin(place: the_place(w.key), pinned: true)
            }
        }
        ui.MenuSeparator()
        if w.controls_desktop {
            ui.MenuItem("Stop controlling the desktop", icon: .ban) {
                on choose: session.stop_desktop_control(group: w.group_key)
            }
        }
        if tabs_in_group(w) > 1 {
            ui.MenuItem("Close tab", icon: .x, destructive: true) {
                on choose: session.close_tab(window(w))
            }
        }
        ui.MenuItem("Close this window", icon: .x, destructive: true) {
            on choose: session.close_window(group: w.group_key)
        }
    }
}

/// The windows of the strip `strip` that stand in front of their group, leading to trailing: one
/// per window of the strip, whatever tabs stand behind it.
fn strip_groups(strip: Text) -> List<device.Window> {
    return device.windows.all
        .filter(v -> v.strip_key == strip and v.tab_index == 0)
        .sort_by(v -> v.place)
}

/// The window its group shows in front: the tab the menu is on, or its group's front tab while a
/// tab behind it carries the menu.
fn group_front(w: device.Window) -> Option<device.Window> {
    return device.windows.all
        .filter(v -> v.group_key == w.group_key)
        .sort_by(v -> v.tab_index)
        .first()
}

/// The window leading `w`'s along its strip, while one stands before it.
fn group_before(w: device.Window) -> Option<device.Window> {
    let front = group_front(w)
    if let f = front {
        return strip_groups(w.strip_key).filter(v -> v.place < f.place).last()
    }
    return .none
}

/// The window trailing `w`'s along its strip, while one stands after it.
fn group_after(w: device.Window) -> Option<device.Window> {
    let front = group_front(w)
    if let f = front {
        return strip_groups(w.strip_key).filter(v -> v.place > f.place).first()
    }
    return .none
}

/// Move the window `w` before the window `before` of its strip: one place along it.
action move_before(
    w: device.Window (label: "The window"),
    before: Text (label: "The window it goes before"),
) (icon: .arrow_left, label: "Move the window left") {
    session.move_tab(
        keep: false,
        tab: w.key,
        strip: w.strip_key,
        before: before,
        workspace: .none,
        display: .none,
    )
}

/// Move the window `w` one place to the trailing side: before the window after the next, or
/// last in its strip while none stands there.
action move_right(w: device.Window (label: "The window")) (
    icon: .arrow_right,
    label: "Move the window right",
) {
    let next = group_after(w)
    if let n = next {
        let beyond = strip_groups(w.strip_key).filter(v -> v.place > n.place).first()
        if let b = beyond {
            session.move_tab(
                keep: false,
                tab: w.key,
                strip: w.strip_key,
                before: b.group_key,
                workspace: .none,
                display: .none,
            )
        } else {
            session.move_tab(
                keep: false,
                tab: w.key,
                strip: w.strip_key,
                before: .none,
                workspace: .none,
                display: .none,
            )
        }
    }
}

/// Resize the strip `s` from an edge carried and let go, as the frame reports it: the width it is
/// taking, the width it had when it was grabbed (both in the shell's pixels), which edge (`0`
/// leading, `1` trailing), whether Shift was held, and the least width the frame let the edge
/// leave the window (its `44rem`, in those same pixels). One arranging action of the session's
/// (`layout.strip.resize`), recorded and undoable like every other, so a press, a script and an
/// agent resize the same way. A caller naming only the first four keeps a small floor of its own.
///
/// A leading edge is the previous window's trailing edge: a window that has one before it moves
/// that window's share, whose width is the one whose edge the pointer holds. Shift trades width
/// between the two windows at the border: what one gains the other loses, and both are set here.
action resize_strip(a: Layout, s: LayoutStrip, at: List<Int>) (
    icon: .columns_2,
    label: "Resize the window",
) {
    let to = at.at(0) ?? 0
    let was = at.at(1) ?? 0
    let side = at.at(2) ?? 1
    let shift = (at.at(3) ?? 0) != 0
    if was > 0 and to > 0 {
        let own = strip_weight(s)
        let strips = row_strips(a, s)
        let total = strips.map(x -> strip_weight(x)).sum()
        // The width the row gave this window, which its edge measures the travel against.
        let row_px = was * total / own
        let previous = strip_lead(a, s)
        if shift {
            let travel = if side == 0 { was - to } else { to - was }
            let after_key = if side == 0 { s.key } else { strip_after(strips, s) }
            let left = if side == 0 { previous } else { .some(s) }
            if let l = left {
                if let r = strips.find(x -> x.key == after_key) {
                    let pair = row_px * (strip_weight(l) + strip_weight(r)) / total
                    // The floor the frame clamped the drag to, in the row's own pixels.
                    let least = at.at(4) ?? 44
                    let left_px = row_px * strip_weight(l) / total
                    let new_left = (left_px + travel).clamp(least, (pair - least).max(least))
                    let new_right = pair - new_left
                    session.resize(
                        the_strip(l.key),
                        permille: weight_for_width(new_left, total, row_px),
                    )
                    session.resize(
                        the_strip(r.key),
                        permille: weight_for_width(new_right, total, row_px),
                    )
                }
            }
        } else if side == 0 {
            // The edge carried is the previous window's trailing edge: that window takes the
            // travel, so the border stands under the pointer.
            if let prev = previous {
                let prev_px = was * strip_weight(prev) / own
                session.resize(
                    the_strip(prev.key),
                    permille: share_for_width(a, prev, prev_px + (was - to), prev_px),
                )
            }
        } else {
            session.resize(the_strip(s.key), permille: share_for_width(a, s, to, was))
        }
    }
}

/// The weight that leaves a window `px` pixels wide in a row `total` weights wide over `row_px`
/// pixels, clamped to the per-mille range a strip stores.
fn weight_for_width(px: Int, total: Int, row_px: Int) -> Int {
    if row_px <= 0 {
        return 667
    }
    (px * total / row_px).clamp(1, 100000)
}

/// The weight a strip takes of its row's width; a usual one where the layout names none.
fn strip_weight(s: LayoutStrip) -> Int {
    if s.width <= 0 { 667 } else { s.width }
}

/// The strips of the row `s` stands in, on its display, in order.
fn row_strips(a: Layout, s: LayoutStrip) -> List<LayoutStrip> {
    a.strips.filter(x -> x.row == s.row and x.display == s.display and not x.floating)
}

/// The strip before `s` in its row; empty when it stands first.
fn strip_lead(a: Layout, s: LayoutStrip) -> Option<LayoutStrip> {
    let strips = row_strips(a, s)
    let at = strips.index_of(s) ?? 0
    strips.at(at - 1)
}

/// The share of its row the window of `s` takes when its trailing edge is carried to `to` pixels
/// from `was`: a row divides its width among its windows by weight, so the weight that leaves this
/// window `to` pixels wide is `to` against the room the row keeps for the others. A row of one
/// window has nothing beside it to give: its weight stays what it was.
///
/// Weights are whole numbers and widths whole pixels, so the arithmetic stays whole: the row's
/// width is the width the window had over the share it had, and the share that puts its edge where
/// the pointer holds it follows. The answer is clamped to the per-mille range a strip stores.
fn share_for_width(a: Layout, s: LayoutStrip, to: Int, was: Int) -> Int {
    let own = if s.width <= 0 { 667 } else { s.width }
    let others = a.strips
        .filter(
            x -> x.key != s.key and x.row == s.row and x.display == s.display and not x.floating,
        )
        .map(x -> if x.width <= 0 { 667 } else { x.width })
        .sum()
    if others <= 0 or was <= 0 or to <= 0 {
        return own
    }
    // The row's width: what the others and this window took, as the layout shared it out.
    let total = own + others
    let row = (was * total + own / 2) / own
    let left = row - to
    if left <= 1 {
        return 100000
    }
    let share = (others * to + left / 2) / left
    if share < 1 {
        return 1
    } else if share > 100000 {
        return 100000
    }
    return share
}

/// The share of its strip a wider window takes: the next preset up, and the widest there is.
fn wider_than(permille: Int) -> Int {
    if permille < 333 {
        return 333
    }
    if permille < 667 {
        return 667
    }
    return 1000
}

/// The share of its strip a narrower window takes: the next preset down, and the narrowest there
/// is.
fn narrower_than(permille: Int) -> Int {
    if permille > 667 {
        return 667
    }
    return 333
}

/// The layout strip `w`'s window stands in: the resource the strip's own actions (resize,
/// maximize) are addressed on, as the layout's place records it.
fn layout_strip(w: device.Window) -> Text {
    if let p = layout.places.find(p -> p.key == w.key) {
        return p.strip
    }
    return w.strip_key
}

/// The strip `w` stands on, as the layout publishes it.
fn strip_of(w: device.Window) -> Option<LayoutStrip> {
    let key = layout_strip(w)
    return layout.strips.find(s -> s.key == key)
}

/// The share of its row the window `w`'s strip keeps, in per-mille; the usual share while the
/// layout names none.
fn strip_width(w: device.Window) -> Int {
    if let s = strip_of(w) {
        if s.width > 0 {
            return s.width
        }
    }
    return 667
}

/// Whether the window `w`'s strip fills the shell alone.
fn strip_maximized(w: device.Window) -> Bool {
    if let s = strip_of(w) {
        return s.maximized
    }
    return false
}

/// How many windows (groups) the band the window `w`'s strip stands in holds.
fn groups_in_band(w: device.Window) -> Int {
    return layout.strips.filter(s -> s.row == w.strip_key).len()
}

/// The row (the band across the shell) the window `w`'s strip stands in.
fn row_of(w: device.Window) -> Text {
    if let s = strip_of(w) {
        return s.row
    }
    return ""
}

/// Give every window of the row the same share of it: what "every window the same" does where a
/// person sees their windows side by side in a band.
action equal_widths(w: device.Window (label: "The window")) (
    icon: .columns_2,
    label: "Equal widths",
) {
    let strips = layout.strips.filter(s -> s.row == row_of(w))
    if strips.len() > 0 {
        let share = 1000 / strips.len()
        for s in strips {
            session.resize(the_strip(s.key), permille: share)
        }
    }
}

/// How many tabs the window `w`'s group holds: a window of several offers its tab's close and a
/// split, one of a single tab does not.
fn tabs_in_group(w: device.Window) -> Int {
    return device.windows.all.filter(v -> v.group_key == w.group_key).len()
}

/// Whether the window `w`'s place is pinned.
fn pinned(w: device.Window) -> Bool {
    if let p = layout.places.find(p -> p.key == w.key) {
        return p.pinned
    }
    return false
}

/// The name of the window in front of the strip `key`, as a menu offering to carry a window there
/// names it: the place's own name, or its app's where it has none, never a place number.
fn menu_strip_name(key: Text) -> Text {
    if let w = show_window_of_strip(key) {
        if let p = layout.places.find(p -> p.key == w.key) {
            if p.name != "" {
                return p.name
            }
        }
        if w.title != "" {
            return w.title
        }
        return w.origin_app
    }
    return "A window"
}

/// The window in front of the layout strip `key`: the first place of it, as its window reads.
fn show_window_of_strip(key: Text) -> Option<device.Window> {
    for p in layout.places.filter(p -> p.strip == key) {
        if let w = device.windows.all.find(w -> w.key == p.key) {
            return w
        }
    }
    return .none
}

/// A full bar can carry strip navigation alongside the strip menu.
/// If the person hides that part, the edge controls remain available.
fn strip_steps_in_bar(s: Shell, wide: Bool) -> Bool {
    wide
        and style_of(viewing) == "so.tilo.shell:strips"
        and s.bar_fit == .full
        and bar_shows(s)
        and not (bar_is_traditional(s) and on_primary())
        and s.bar_parts.any(p -> p.kind == .strip and p.shown)
}

/// Keep the arrows in place at either end so a repeated press never
/// lands on New strip. The strip menu still jumps to any row by name.
view strip_steps(rows: List<LayoutRow>, current: LayoutRow, workspace: Text) {
    let at = rows.index_of(current) ?? 0
    let number = at + 1
    let before = rows.at(at - 1)
    let after = rows.at(number)
    row(gap: if shell.bar_size == .small { .sibling } else { .related }, align: .center) {
        ui.Button(
            if let previous = before {
                "Previous strip: {previous.name}"
            } else { "Previous strip" },
            icon: .chevron_left,
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
            enabled: before != .none,
            description: if before == .none { "Already on the first strip" },
        ) {
            on press: session.show_strip(workspace: workspace, strip: before?.key ?? current.key)
        }
        ui.Text(
            "{number} of {rows.len()}",
            reserve: "{rows.len()} of {rows.len()}",
            role: .caption,
            secondary: true,
            numeric: true,
            lines: 1,
        )
        ui.Button(
            if let next = after { "Next strip: {next.name}" } else { "Next strip" },
            icon: .chevron_right,
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
            enabled: after != .none,
            description: if after == .none { "Already on the last strip" },
        ) {
            on press: session.show_strip(workspace: workspace, strip: after?.key ?? current.key)
        }
        ui.Button(
            "New strip",
            icon: .plus,
            icon_only: true,
            role: .bar,
            size: if shell.bar_size == .small {
                .small
            } else if shell.bar_size == .large { .large } else { .regular },
        ) {
            on press: session.new_strip()
        }
    }
}

/// A short shelf below the windows when the bar cannot hold the
/// controls. Its natural height keeps every window action reachable.
view strip_count(a: Layout, has_bar: Bool, joined: Bool) {
    if let held = shown_workspace(a) {
        let rows = rows_of(a, held.key)
        if let current = row_in_front_here(a, rows) ?? rows.first() {
            if joined {
                strip_steps(rows, current, held.key)
            } else if rows.len() > 1 or not has_bar and row_holds_a_window(a, current.key) {
                row(distribute: .center, align: .center) {
                    ui.Chrome(shape: .rounded, edge: .bottom, material: .calm) {
                        strip_steps(rows, current, held.key)
                    }
                }
            }
        }
    }
}
