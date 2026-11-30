/// A week of work: a standup that repeats, a review with a guest, a whole day out and the
/// tasks around them, so a capture shows the calendar as a person keeps it.
scenario "a week of work" {
    let work = calendar.calendars.insert(Calendar(name: "Work", color: "emerald"))
    let standup = calendar.events.insert(
        Event(
            title: "Standup",
            start: "2026-06-29T09:00:00",
            end: "2026-06-29T09:15:00",
            day: Date("2026-06-29"),
            end_day: Date("2026-06-29"),
            calendar: .some(work),
            recurrence: "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            repeat: .weekdays,
        ),
    )
    for day in ["MO", "TU", "WE", "TH", "FR"] {
        standup.recurrence_weekdays.add(day)
    }
    let review = calendar.events.insert(
        Event(
            title: "Design review",
            start: "2026-06-30T14:00:00",
            end: "2026-06-30T15:00:00",
            day: Date("2026-06-30"),
            end_day: Date("2026-06-30"),
            timezone: "Europe/Berlin",
            location: "Room 2",
            calendar: .some(work),
        ),
    )
    review.attendees.insert(Attendee(name: "Sam Rivera", email: "sam@example.org"))
    calendar.events.insert(
        Event(
            title: "Offsite",
            start: "2026-07-01T00:00:00",
            end: "2026-07-02T00:00:00",
            all_day: true,
            day: Date("2026-07-01"),
            end_day: Date("2026-07-01"),
            location: "Riverside",
            calendar: .some(work),
        ),
    )
    let website = calendar.projects.insert(Project(name: "Website", color: .amber))
    let notes = calendar.tasks.insert(
        Task(
            title: "Draft the release notes",
            due: .some(Date("2026-06-30")),
            priority: .high,
            project: .some(website),
        ),
    )
    calendar.tasks.insert(
        Task(title: "Book the room", project: .some(website), parent: .some(notes)),
    )
    calendar.tasks.insert(Task(title: "Send the invite", due: .some(Date("2026-06-29"))))
    // The window stands on the week the review is in.
    calendar.anchor_at = Time("2026-06-29T00:00:00Z")
}
