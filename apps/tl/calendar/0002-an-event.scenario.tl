/// One event on its own, open: the page a person reads of it.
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
    e.attendees.insert(Attendee(name: "Sam Rivera", email: "sam@example.org"))
    e
}
