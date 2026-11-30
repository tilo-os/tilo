/// The shell's chrome as each preset lays it out: the bar on the edge and fit the preset gives
/// it, the dock on its own, shown the way it says. A person who picks one sees this, and a shot
/// of each is what the layout check keeps per theme: the bar's parts still line up (the run
/// spreads them, never pressing them into the left edge) and the dock's items sit on their
/// edge, the Windows preset's taskbar carrying the time and the status at its end.
///
/// They never touch a person's own document: a real first launch starts empty.
scenario "the default shell" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(
        device.time,
        device.Time(
            clock: "4:28 PM",
            year: 2026,
            month: 11,
            day: 24,
            weekday: 2,
            week_start: 1,
            month_name: "November",
            days_in_month: 30,
            first_weekday: 7,
            weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            weekday_names: [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    // A calendar the person keeps: the widget layer draws it in the shell's shots, and the
    // layout check lays it out at every size.
    stage(
        settings.widgets,
        settings.Widgets(calendar: settings.WidgetPrefs(enabled: true, show: .always)),
    )
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(
        DockItem(
            key: "chat",
            title: "Chat",
            icon: "message-square",
            running: true,
            badge: 2,
            attention: true,
        ),
    )
    s.dock_items.insert(DockItem(key: "files", title: "Files", icon: "folder"))
}
