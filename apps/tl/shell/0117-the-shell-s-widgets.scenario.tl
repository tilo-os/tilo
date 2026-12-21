/// The widgets the person keeps on the shell: what plays, who is here, today's date and what the
/// machine is doing, each in its quiet form where they left it.
scenario "the shell's widgets" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.time,
        device.Time(
            clock: "4:28 PM",
            year: 2026,
            month: 11,
            day: 29,
            weekday: 6,
            week_start: 1,
            month_name: "November",
            days_in_month: 30,
            first_weekday: 6,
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
    stage(device.live, playing_here_and_on_the_phone())
    stage(device.people, device.People(rows: people_rows(), me: me_here()))
    stage(
        device.processes,
        device.Processes(
            serving: true,
            sampled_ms: 1795500600000,
            interval_ms: 1500,
            machine: device.Machine(
                hostname: "ada-laptop",
                kernel: "6.17.1-200.fc43.x86_64",
                logical_cpus: 8,
                uptime_secs: 93784,
                cpu: device.Cpu(
                    total: 23.4,
                    history: [14.0, 16.5, 19.0, 18.2, 21.0, 25.4, 28.0, 26.2, 22.5, 20.0],
                ),
                memory: device.Memory(
                    total: 34359738368,
                    available: 20615843020,
                    history: [36.0, 36.5, 37.2, 38.0, 37.4],
                ),
                network: device.ProcessesNetwork(rx_per_sec: 0.0, tx_per_sec: 0.0),
                thermal: [device.Thermal(name: "cpu", celsius: 47.0)],
            ),
        ),
    )
    stage(
        settings.widgets,
        settings.Widgets(
            music: settings.WidgetPrefs(enabled: true, show: .always),
            team: settings.WidgetPrefs(enabled: true, show: .always),
            calendar: settings.WidgetPrefs(enabled: true, show: .always),
            system_monitor: settings.WidgetPrefs(enabled: true, show: .always),
            people_overlay: settings.PeopleOverlayPrefs(pinned: false, edge: .right),
        ),
    )
}
