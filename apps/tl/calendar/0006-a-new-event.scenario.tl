/// An event still being made: the page New event opens, empty of anything a person wrote.
scenario "a new event" -> Event {
    calendar.events.insert(
        Event(
            title: "",
            start: "2026-06-30T14:00:00",
            end: "2026-06-30T15:00:00",
            day: Date("2026-06-30"),
            end_day: Date("2026-06-30"),
        ),
    )
}
