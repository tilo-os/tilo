/// One date of a repeating event on its own, open: the page it shows where it stands.
scenario "a moment" -> Moment {
    let e = calendar.events.insert(
        Event(
            title: "Standup",
            start: "2026-06-29T09:00:00",
            end: "2026-06-29T09:15:00",
            day: Date("2026-06-29"),
            end_day: Date("2026-06-29"),
            recurrence: "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            repeat: .weekdays,
            recurrence_every: 2,
            recurrence_until: .some(Date("2026-08-31")),
        ),
    )
    for day in ["MO", "TU", "WE", "TH", "FR"] {
        e.recurrence_weekdays.add(day)
    }
    Moment(event: e, at: Time("2026-06-30T09:00:00Z"), day: Date("2026-06-30"))
}
