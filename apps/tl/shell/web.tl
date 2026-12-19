/// The web workspace shell style: a collapsible left rail (icon-only when collapsed, full
/// navigation list when expanded) beside the active app view, with no desktop top bar, clock or
/// floating bottom dock. Uses the shell's own `device.apps`, `device.overlays`, `device.search`,
/// `device.live`, `launcher()` and `workspaces()`, with a top workspace switcher menu and a bottom
/// profile / member / appearance menu — 100% pure `tilo-ui`.
view web(a: Layout) {
    state active_app: Text = "so.tilo.assistant"
    let focused_app = if let w = device.windows.all.find(x -> x.focused) {
        w.app_key
    } else { active_app }
    let pinned = web_rail_apps()
    let browsing = device.overlays.here == "apps"
    let searching = device.overlays.here == "launcher"
    layers {
        if browsing or searching {
            stack(at: .top, align: .center, gap: .related, padding: .related, fill) {
                row(gap: .tight, align: .center) {
                    ui.Button("All apps", icon: .layout_grid, role: .plain, toggled: browsing) {
                        on press: device.show_surface(device.overlays, surface: "apps")
                    }
                    ui.Button("Search", icon: .search, role: .plain, toggled: searching) {
                        on press: device.show_surface(device.overlays, surface: "launcher")
                    }
                }
                if browsing {
                    ui.FloatingPanel(label: "All apps") {
                        for item in apps_matching("") {
                            ui.ListRow(
                                item.name,
                                icon: item.icon,
                                selected: item.key == focused_app,
                            ) {
                                on activate: session.open_app(app: item.key)
                            }
                        }
                        on dismiss: close_launcher()
                    }
                } else {
                    launcher()
                }
            }
        } else if device.overlays.here == "workspaces" {
            // The page covers the rail. Keep its way out in reach as the page scrolls.
            stack(gap: .none, fill) {
                row(padding: .tight, align: .center) {
                    spacer
                    ui.Button("Close", icon: .x, role: .plain, size: .large) {
                        on press: device.close_surface(device.overlays, part: "workspaces")
                    }
                }
                scroll(fill) {
                    workspaces()
                }
            }
        } else if space.height < 10.0 {
            // The workspace reserves its own view controls outside this rail.
            // Fit the pins between the workspace, apps, search and profile controls.
            let room = space.width * space.rem
            let count = ((room - 176.0) / 60.0)
                .max(0.0)
                .min(if room < 440.0 { 1.0 } else { 4.0 })
                .to_int()
            row(gap: .tight, padding: .tight, align: .center, distribute: .between, fill) {
                web_workspace_menu(a, icon_only: true)
                for item in pinned.take(count) {
                    ui.Button(
                        item.name,
                        icon: item.icon,
                        icon_only: true,
                        role: .plain,
                        toggled: focused_app == item.key,
                    ) {
                        on press: set(active_app, item.key).then(session.open_app(app: item.key))
                    }
                }
                ui.Button("All apps", icon: .layout_grid, icon_only: true, role: .plain) {
                    on press: device.show_surface(device.overlays, surface: "apps")
                }
                ui.Button("Search", icon: .search, icon_only: true, role: .plain) {
                    on press: device.show_surface(device.overlays, surface: "launcher")
                }
                web_profile_menu(a, icon_only: true)
            }
        } else {
            stack(gap: .tight, padding: .tight, align: .center, fill) {
                web_workspace_menu(a, icon_only: true)
                ui.Rule()
                for item in pinned {
                    ui.Button(
                        item.name,
                        icon: item.icon,
                        icon_only: true,
                        role: .plain,
                        toggled: focused_app == item.key,
                    ) {
                        on press: set(active_app, item.key).then(session.open_app(app: item.key))
                    }
                }
                ui.Button("All apps", icon: .layout_grid, icon_only: true, role: .plain) {
                    on press: device.show_surface(device.overlays, surface: "apps")
                }
                spacer
                if not device.live.rows.is_empty() {
                    ui.Button(
                        "Live activity",
                        icon: .headphones,
                        icon_only: true,
                        role: .plain,
                        toggled: true,
                    ) {
                        on press: set(active_app, "so.tilo.chat")
                            .then(session.open_app(app: "so.tilo.chat"))
                    }
                }
                ui.Button("Search", icon: .search, icon_only: true, role: .plain) {
                    on press: device.show_surface(device.overlays, surface: "launcher")
                }
                ui.Button(
                    "Settings",
                    icon: .settings,
                    icon_only: true,
                    role: .plain,
                    toggled: focused_app == "so.tilo.settings",
                ) {
                    on press: set(active_app, "so.tilo.settings")
                        .then(session.open_app(app: "so.tilo.settings"))
                }
                web_profile_menu(a, icon_only: true)
            }
        }
    }
}

/// Top workspace switcher menu: switch workspaces, create/join, invite members, or open
/// workspace & member settings.
view web_workspace_menu(a: Layout, icon_only: Bool) {
    let current = web_current_workspace(a)
    ui.MenuButton(current, icon: .layers, icon_only: icon_only, role: .plain) {
        if not a.workspaces.is_empty() {
            for w in a.workspaces {
                if w.current {
                    ui.MenuItem(w.name, checked: true)
                } else {
                    ui.MenuItem(w.name, checked: false) {
                        on choose: session.switch_workspace(workspace: w.key)
                    }
                }
            }
            ui.MenuSeparator()
        } else if not device.devices.workspaces.is_empty() {
            for w in device.devices.workspaces {
                let is_here = w.key == device.devices.workspace
                if is_here {
                    ui.MenuItem(w.name, checked: true)
                } else {
                    ui.MenuItem(w.name, checked: false) {
                        on choose: session.switch_workspace(workspace: w.key)
                    }
                }
            }
            ui.MenuSeparator()
        }
        ui.MenuItem("New workspace", icon: .plus) {
            on choose: session.new_workspace()
        }
        ui.MenuItem("Join a workspace", icon: .users) {
            on choose: session.join_workspace()
        }
        ui.MenuItem("Invite members", icon: .user_plus) {
            on choose: device.show_invite(device.invite)
        }
        ui.MenuSeparator()
        ui.MenuItem("Members & workspace settings", icon: .settings) {
            on choose: session.workspace_settings()
        }
        ui.MenuItem("All workspaces", icon: .layers) {
            on choose: device.show_surface(device.overlays, surface: "workspaces")
        }
    }
}

/// Bottom profile, member settings, and appearance menu.
view web_profile_menu(a: Layout, icon_only: Bool) {
    let me = if a.person != "" { a.person } else { "Account" }
    ui.MenuButton(me, icon: .user, icon_only: icon_only, role: .plain) {
        ui.MenuItem("Profile & identity", icon: .user) {
            on choose: session.open_app(app: "so.tilo.settings")
        }
        ui.MenuItem("Recovery words", icon: .key) {
            on choose: device.show_surface(device.overlays, surface: "recovery-words")
        }
        ui.MenuItem("Members & permissions", icon: .users) {
            on choose: session.workspace_settings()
        }
        ui.MenuItem("Settings", icon: .settings) {
            on choose: session.open_app(app: "so.tilo.settings")
        }
        ui.MenuItem("Use hosted page", icon: .globe) {
            on choose: device.show_surface(device.overlays, surface: "server-peer")
        }
        ui.MenuSeparator()
        ui.MenuItem("Switch appearance", icon: .sun) {
            on choose: device.show_surface(device.overlays, surface: "toggle-theme")
        }
    }
}

/// Primary workspace apps shown on the web rail, drawn from the workspace's installed apps
/// (`device.apps.installed`) rather than a hardcoded list.
fn web_rail_apps() -> List<device.App> {
    let installed = device.apps.installed
    let primary = installed.filter(
        a -> a.key == "so.tilo.assistant"
            or a.key == "so.tilo.file-explorer"
            or a.key == "so.tilo.file_explorer"
            or a.key == "so.tilo.files"
            or a.key == "so.tilo.notes"
            or a.key == "so.tilo.word_processor"
            or a.key == "so.tilo.word-processor"
            or a.key == "so.tilo.chat"
            or a.key == "so.tilo.tasks"
            or a.key == "so.tilo.calendar",
    )
    if not primary.is_empty() { primary } else { installed.take(8) }
}

/// Whether the app renders its own left sidebar (`Files`, `Chat`, `Notes`, `Settings`, `Mail`):
/// collapsing the outer workspace rail to its 52px icon strip prevents two full-text sidebars
/// from stacking side by side.
fn web_app_has_sidebar(key: Text) -> Bool {
    key == "so.tilo.file-explorer"
        or key == "so.tilo.file_explorer"
        or key == "so.tilo.files"
        or key == "so.tilo.chat"
        or key == "so.tilo.notes"
        or key == "so.tilo.tasks"
        or key == "so.tilo.calendar"
        or key == "so.tilo.settings"
        or key == "so.tilo.mail"
}

/// Name of the active workspace, from the layout or device workspaces.
fn web_current_workspace(a: Layout) -> Text {
    if let w = a.workspaces.find(x -> x.current) {
        return w.name
    }
    if let w = device.devices.workspaces.find(x -> x.key == device.devices.workspace) {
        return w.name
    }
    "Workspace"
}
