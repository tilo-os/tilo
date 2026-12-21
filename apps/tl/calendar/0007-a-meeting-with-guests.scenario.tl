/// An organised meeting with mixed replies, including a guest invited by address alone.
scenario "a meeting with guests" -> Event {
    let e = calendar.events.insert(
        Event(
            title: "Project review",
            start: "2026-06-30T14:00:00",
            end: "2026-06-30T15:00:00",
            day: Date("2026-06-30"),
            end_day: Date("2026-06-30"),
            organizer: "ada@example.org",
        ),
    )
    e.attendees.insert(Attendee(name: "Sam Rivera", email: "sam@example.org", status: "accepted"))
    e.attendees.insert(Attendee(name: "lee@example.org", email: "lee@example.org"))
    e
}
