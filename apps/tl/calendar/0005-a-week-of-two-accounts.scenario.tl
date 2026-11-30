/// A week of two account's calendars: a capture of the sidebar shows each account's heading
/// wearing its first calendar's colour and saying what its last sync brought in.
scenario "a week of two accounts" {
    calendar.accounts.insert(
        Account(
            key: "northwind",
            address: "ada@northwind.example",
            name: "Northwind",
            server: "dav.northwind.example",
            read_only: false,
            trouble: "",
            online: true,
            checking: false,
            fetched: Time("2026-06-29T07:40:00Z"),
            calendars: 2,
            events: 12,
        ),
    )
    calendar.accounts.insert(
        Account(
            key: "lakeside",
            address: "ada@lakeside.example",
            name: "Lakeside",
            server: "dav.lakeside.example",
            read_only: false,
            trouble: "",
            online: true,
            checking: false,
            fetched: Time("2026-06-29T07:41:00Z"),
            calendars: 1,
            events: 3,
        ),
    )
    let team = calendar.calendars.insert(
        Calendar(name: "Team", color: "emerald", account: "northwind"),
    )
    calendar.calendars.insert(Calendar(name: "Holidays", color: "amber", account: "northwind"))
    calendar.calendars.insert(Calendar(name: "Pavilion", color: "blue", account: "lakeside"))
    calendar.events.insert(
        Event(
            title: "Design review",
            start: "2026-06-30T14:00:00",
            end: "2026-06-30T15:00:00",
            day: Date("2026-06-30"),
            end_day: Date("2026-06-30"),
            location: "Room 2",
            calendar: .some(team),
        ),
    )
    calendar.events.insert(
        Event(
            title: "Standup",
            start: "2026-06-29T09:00:00",
            end: "2026-06-29T09:15:00",
            day: Date("2026-06-29"),
            end_day: Date("2026-06-29"),
            calendar: .some(team),
        ),
    )
    calendar.anchor_at = Time("2026-06-29T00:00:00Z")
    // The workspace's accounts as the connector reports them: the two the calendars above come
    // from, each with the calendars it holds, so the window's accounts place lists what the
    // sidebar's accounts say.
    stage(
        accounts.accounts,
        accounts.Accounts(
            accounts: [
                accounts.AccountView(
                    id: "northwind",
                    kind: .calendar,
                    name: "Northwind",
                    address: "ada@northwind.example",
                    username: "ada@northwind.example",
                    provider: "other",
                    status: .connected,
                    words: "",
                    devices: [],
                    enabled: true,
                    incoming: "",
                    outgoing: "",
                    identities: [],
                    calendars: [
                        accounts.CalendarView(
                            id: "team",
                            name: "Team",
                            visible: true,
                            read_only: false,
                        ),
                        accounts.CalendarView(
                            id: "holidays",
                            name: "Holidays",
                            visible: true,
                            read_only: false,
                        ),
                    ],
                    services: accounts.AccountServices(
                        mail: false,
                        calendar: true,
                        files: false,
                    ),
                    files_mode: "",
                    paused: false,
                    service: "caldav",
                    scope: "",
                ),
                accounts.AccountView(
                    id: "lakeside",
                    kind: .calendar,
                    name: "Lakeside",
                    address: "ada@lakeside.example",
                    username: "ada@lakeside.example",
                    provider: "other",
                    status: .connected,
                    words: "",
                    devices: [],
                    enabled: true,
                    incoming: "",
                    outgoing: "",
                    identities: [],
                    calendars: [
                        accounts.CalendarView(
                            id: "pavilion",
                            name: "Pavilion",
                            visible: true,
                            read_only: false,
                        ),
                    ],
                    services: accounts.AccountServices(
                        mail: false,
                        calendar: true,
                        files: false,
                    ),
                    files_mode: "",
                    paused: false,
                    service: "caldav",
                    scope: "",
                ),
            ],
            connected: [],
            now_ms: 0,
        ),
    )
}
