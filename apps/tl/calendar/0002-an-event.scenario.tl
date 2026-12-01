/// One event on its own, open: the page a person reads of it, with the changes it went through:
/// a colleague invited a guest, gave it whole days and moved it on, so its history reads as
/// they did.
scenario "an event" -> Event {
    let e = calendar.events.insert(
        Event(
            title: "Design review",
            start: "2026-06-30T14:00:00",
            end: "2026-06-30T15:00:00",
            day: Date("2026-06-30"),
            end_day: Date("2026-06-30"),
            timezone: "Europe/Berlin",
            location: "Room 2",
        ),
    )
    let ada = person("Ada")
    invoke(invite(e, "Sam Rivera", "sam@example.org"), by: ada, at: 2026-06-29T09:30Z)
    invoke(make_all_day(e), by: ada, at: 2026-06-29T10:00Z)
    invoke(move_to_day(e, 2026-07-01), by: ada, at: 2026-06-29T10:30Z)
    e
}
