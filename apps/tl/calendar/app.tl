app so.tilo.calendar "Calendar" (
    icon: .calendar,
    category: .office,
    tagline: "The workspace's events: the week, the month, and who is coming",
    keywords: ["calendar", "events", "schedule", "week", "month", "agenda", "appointments", "meetings", "invitations", "caldav", "ics", "shared calendar", "ical", "planner", "apple calendar", "gnome calendar", "korganizer", "merkuro", "termine", "termin", "terminplaner", "planer", "ereignisse", "besprechung", "verabredungen"],
    splash_budget: 250,
)

use so.tilo.mail as mail
use so.tilo.contacts as contacts
use so.tilo.settings as settings
use so.tilo.session as session
use tilo.accounts as accounts
use tilo.workspace as workspace

/// Someone invited to an event, and what they answered: `needs-action` until they say.
type Attendee (origin: caldav.attendee, title: email) {
    name: Text
    /// Their email address, where the invitation goes, and what names them here.
    email: Text
    /// What they answered: `needs-action`, `accepted`, `declined` or `tentative`.
    status: Text = "needs-action"
    /// What part they take: `required`, `optional` or `chair`.
    role: Text = "required"
}

/// One of the workspace's calendar accounts, and how its server answers: the window says a
/// server that cannot be reached, a change it will not take, and when its calendars last came.
/// The account itself, its address and servers, is the workspace settings'; the system keeps
/// this in step with what its server says.
type Account (origin: caldav.account) {
    /// The account's id, as the workspace settings name it.
    key: Text merge register
    /// The name it signs in with.
    address: Text
    /// What it is called.
    name: Text
    /// The server address the person typed.
    server: Text
    /// Whether nothing is ever written to its server.
    read_only: Bool
    /// What the account's server said when it could not be reached, in its words: empty while
    /// it stands well.
    trouble: Text
    /// Whether the server answers.
    online: Bool
    /// Whether the server is being asked now, so the window says what is under way.
    checking: Bool
    /// When the account's calendars were last taken in from its server, as the clock the person
    /// read it at: 1970 when they never were.
    fetched: Time = Time("1970-01-01T00:00:00Z")
    /// How many calendars the account's last sync found on its server.
    calendars: Int = 0
    /// How many entries that sync brought in: new to the workspace or changed since it saw them.
    events: Int = 0
}

/// How much a task matters, most urgent last.
enum Priority {
    /// No priority
    none
    /// Low
    low
    /// Medium
    medium
    /// High
    high
}

/// The colours a calendar, an event or a project can take, each a place in the theme.
enum Color {
    indigo
    emerald
    amber
    red
    blue
    violet
    slate
}

/// A project: what a set of events and tasks is for, and the colour it takes.
type Project (title: name) {
    name: Text
    color: Color = .indigo
    /// Where it lists among the projects.
    order: Int = 0
}

/// A task: what to do, by when, and in which project.
type Task (title: title, untitled: "New task") {
    title: Text
    done: Bool = false
    /// The day it is due by, if any.
    due: Option<Date> = .none
    /// When to tell whoever is doing it that its moment came, if a reminder is set.
    remind: Option<Time> = .none
    /// Anything worth remembering about it.
    notes: RichText
    priority: Priority = .none
    /// The project it belongs to; none while it waits in the inbox.
    project: Option<Project> = .none
    /// The task it is a step of; none for a task of its own.
    parent: Option<Task> = .none

    search {
        filter "Inbox" = project == .none and due == .none and not done (icon: .inbox)
        filter "Today" = not done and due <= today (icon: .star)
        filter "Upcoming" = due > today and not done (icon: .calendar)
        filter "Done" = done (icon: .circle_check)
        filter due
        filter project
        filter priority
        filter parent
    }
}

/// Something happening on a day: what, when, where, and who is coming.
///
/// Its calendar belongs to the workspace, so the workspace's own calendar is one of this type too,
/// an ordinary record no account holds; an event of an account's calendar is kept in step with that
/// account's server by the calendar service, which leaves the workspace's own alone.
type Event (origin: caldav.event, title: title, untitled: "New event") {
    /// The entry's id: its `UID`, the name its server and every client know it by.
    key: Text merge register
    /// Where its server keeps it; empty for an entry no server holds.
    href: Text merge register
    /// The version its server last gave it, so a change is written only over what was read.
    etag: Text merge register
    title: Text
    /// The wall time it starts at, as a calendar writes it: `2026-11-24T09:00:00`.
    start: Text
    /// The wall time it ends at, the same way.
    end: Text
    /// Whether it takes the whole day rather than the hours it names.
    all_day: Bool merge register = false
    /// The zone its wall times are read in: empty or `floating` for the same time of day
    /// everywhere, else `UTC` or an IANA zone such as `Europe/Berlin`. An instant is derived from
    /// the wall and the zone where it is read.
    timezone: Text = "floating"
    location: Text = ""
    /// What the server says of it: its description, as text.
    notes: Text = ""
    /// What the person writes of it, in rich text.
    body: RichText
    /// Who is coming, and what each answered.
    attendees: Collection<Attendee> (label: "Guests")
    /// The person's own words for what kind of event it is.
    categories: Set<Text>
    /// Its frequency, in iCalendar's words (for example, weekly); empty for one that does not repeat.
    /// The interval, the end and the days it comes on stand in their own fields.
    recurrence: Text = ""
    /// How it repeats: which unit the rule counts in.
    repeat: Repeat = .none
    /// How often the repeat comes, in its own unit: every 2 weeks is 2.
    recurrence_every: Int merge register = 1
    /// The last day it repeats by, if it ends on a day.
    recurrence_until: Option<Date> = .none
    /// How many times it repeats in all, if it ends after a count.
    recurrence_count: Option<Int> = .none
    /// The days of the week it repeats on, as `MO`..`SU`; empty for the day it stands on.
    recurrence_weekdays: Set<Text>
    /// The days its series leaves out, each as a day's text.
    exdates: Set<Text>
    /// The day it stands on: kept with its moments so a window finds it by a day of its own.
    day: Date = Date("1970-01-01")
    /// The day it ends on, kept with `end` as `day` is kept with `start`: a day past the first
    /// stands for every day it runs through. A whole-day event ends at the next midnight, so its
    /// last day is the one before.
    end_day: Date = Date("1970-01-01")
    /// The colour it takes: the name of one of the palette's places, empty for its calendar's.
    color: Text = ""
    /// What the calendar service files it under; the server holds nothing of it.
    project: Text merge register = ""
    /// The project the person files it under.
    filed_under: Option<Project> = .none
    /// The address of whoever organises it; empty while this workspace does.
    organizer: Text merge register = ""
    /// Whether one date of a series is cancelled rather than moved.
    cancelled: Bool merge register = false
    /// The calendar it belongs to: the workspace's own while none.
    calendar: Option<Calendar> = .none
    /// When to tell the people coming that its next date starts, as the instant the trigger
    /// fires at: 1970 for none. Each date of a series is told of, one after another.
    remind: Time = Time("1970-01-01T00:00:00Z")
    /// How long before each date it starts the people coming are told, in minutes: 0 for when
    /// it starts, and -1 for no reminder. What a date's moment is worked out from.
    remind_min: Int = -1
    /// The event this one stands apart from, when it is one date of a series changed on its
    /// own; none for an event of its own and for the series itself.
    recurrence_of: Option<Event> = .none
    /// The date of the series this one stands in for, when it is one date changed on its own.
    /// The wall time this date of a series would have started at, as its series writes it.
    original_start: Text merge register = ""

    // When it is, as a person says it: its times, whether it takes whole days, and the days kept
    // beside them are one fact, so a change of any reads as one ("Today 2:00–3:00 PM → Tomorrow,
    // all day").
    group when: start, end, all_day, day, end_day

    search {
        filter "Upcoming" = end_day >= today (icon: .calendar)
        filter "Coming" = end_day >= today or recurrence != ""
        filter "Today" = day == today (icon: .star)
        filter "Repeating" = recurrence != "" (icon: .repeat)
        filter day
        filter calendar
        filter recurrence_of
        sort start a_z
        hide timezone
        hide repeat
        hide recurrence
        hide exdates
    }
}

/// A calendar: the color-coded place events are kept. The workspace's own has no account and is an
/// ordinary record; one of an account's is kept in step with that account's server.
type Calendar (origin: caldav.calendar, title: name) {
    /// The calendar's id: the address its server keeps it at, or one given to a calendar of the
    /// workspace's own.
    key: Text merge register
    /// The key of the account whose server holds it; empty for one of the workspace's own.
    account: Text merge register
    /// How far the server's changes were read the last time, so a restart asks only for more.
    sync_token: Text merge register
    name: Text
    /// The colour it is drawn in: the name of one of the palette's places.
    color: Text = ""
    /// Whether its server lets this workspace add and change its events.
    writable: Bool = true
}

/// One person's window: the calendars they keep out of it. It is the person's own, so every
/// member keeps their own out, and one person's window never hides a calendar from another's.
type Display (readers: author) {
    /// The calendars they keep out of the window, as their ids.
    hidden: Text = ""
}

/// The workspace's events and its calendars.
type Calendars {
    events: Collection<Event>
    calendars: Collection<Calendar>
    /// The calendar accounts the workspace settings hold, each saying how its server answers.
    accounts: Collection<Account>
    /// Every task the calendar keeps, in the order people put them.
    tasks: Collection<Task>
    projects: Collection<Project>
    /// Each member's own window: the calendars they keep out of it, one record each.
    displays: Collection<Display>
    /// The moment the window stands on: the day it shows, at that day's midnight where the person
    /// is, so the timeline's anchor is the day itself whatever their zone. This week when they
    /// open the calendar.
    anchor_at: Time = Time("1970-01-01T00:00:00Z")
}

root calendar: Calendars

default view window for Calendars

default view event_page for Event

default view task_page for Task

default view moment_page for Moment

row view event_row for Event

/// What a workspace's calendar starts with: its own calendar, which holds events an account does
/// not, so an event can be made the moment the calendar opens.
initial action own(c: Calendars) {
    c.calendars.insert(Calendar(name: std.say("My calendar")))
}

/// Opening the calendar shows this week.
opened action land(c: Calendars) uses time {
    let day = midnight(today, now)
    if c.anchor_at != day {
        c.anchor_at = day
    }
}

/// Starts an event on a day the person points at, at nine in the morning for an hour, or at
/// the moment the words name.
primary action new_event(
    c: Calendars,
    title: Text = "",
    day: Option<Date> = .none,
    at: Option<Time> = .none,
    minutes: Option<Int> = .none,
) -> Event uses time (icon: .plus, label: "New event") {
    require c.calendars.first()?.writable != false "This calendar is connected for reading only, so nothing in it is changed"
    // A time already names an instant. Use its local date for the same days Busy reads.
    let d = if let given = at { given.day() } else { day ?? today }
    // A line that names only a day makes an event of the whole day, as the Rust app's quick
    // add did; a day's own entry says the time of day it starts at, and the bar's button starts
    // one at the next quarter hour. What is written is the wall time where the person is, as a
    // floating time: nine is nine wherever it is read.
    let all_day = at == .none and day != .none
    let midnight = Time.parse("{d.iso()}T00:00:00", near: now) ?? now
    let moment = if let given = at {
        given
    } else if day == .none { quarter_on(now, now) } else { midnight }
    let end = if all_day { moment + 1d } else { moment + Duration((minutes ?? 60) * 60) }
    let start_wall = moment.wall("floating") ?? "{d.iso()}T00:00:00"
    let end_wall = end.wall("floating") ?? start_wall
    c.events.insert(
        Event(
            title: title,
            start: start_wall,
            end: end_wall,
            all_day: all_day,
            day: d,
            end_day: end_day_of(all_day, Date.parse(end_wall, near: now) ?? today),
            timezone: "floating",
            calendar: c.calendars.first(),
        ),
    )
}

/// Makes an event of one line a person types: "Lunch with Sam friday 1pm" starts lunch with Sam
/// at one on Friday, "Workshop tomorrow at 10 for 90 min" runs ninety minutes from ten tomorrow,
/// "Trip on 2026-11-03 at 8:00" lands on that day, and "Dinner tonight" is at eight. The words
/// that said when are the line's alone; everything else is the title. A line that names no day
/// lands on the day the window is looking at, and one that names no time starts on the next
/// quarter hour, a hour long.
action quick_add(c: Calendars, line: Text) -> Event uses time (
    icon: .text_cursor,
    label: "Quick add",
    key: "Shift+N",
) {
    let anchor = quick_anchor(c, now)
    let parts = quick_parts(line, now, anchor)
    let title = parts.at(0) ?? ""
    let start_wall = parts.at(1) ?? ""
    let end_wall = parts.at(2) ?? ""
    let day = Date.parse(start_wall, near: now) ?? anchor
    c.events.insert(
        Event(
            title: title,
            start: start_wall,
            end: end_wall,
            all_day: false,
            day: day,
            end_day: Date.parse(end_wall, near: now) ?? day,
            timezone: "floating",
            calendar: c.calendars.first(),
        ),
    )
}

/// The day a quick-add line that names none lands on: the day the window stands on, or today
/// when the window has not said.
fn quick_anchor(c: Calendars, now: Time) -> Date {
    let day = c.anchor_at.day()
    if day.year() < 2000 { now.day() } else { day }
}

/// The quick-add line read into `[title, start wall time, end wall time]`, the wall times in the
/// form a calendar writes. The day, the clock and the length are each read once, from the first
/// words that name them; those words leave the title.
fn quick_parts(line: Text, now: Time, anchor: Date) -> List<Text> {
    let words = line.split(" ")
    let said = words.map(w -> w.lower())
    let taken = Map<Bool>()
    let at = words.map((w, i) -> i)
    // The day: today, tonight, tomorrow, a weekday (with `next` before it), or a day as written.
    let chosen = Map<Text>()
    let tonight = Map<Bool>()
    for i in at {
        if chosen.get("d") == .none {
            let w = said.at(i) ?? ""
            let next = if i > 0 { said.at(i - 1) ?? "" } else { "" }
            if w == "today" {
                chosen.put("d", anchor.iso())
                taken.put(i.to_text(), true)
            } else if w == "tonight" {
                chosen.put("d", anchor.iso())
                tonight.put("on", true)
                taken.put(i.to_text(), true)
            } else if w == "tomorrow" {
                chosen.put("d", (anchor + 1d).iso())
                taken.put(i.to_text(), true)
            } else if w == "on" and quick_day(said.at(i + 1) ?? "", now) != .none {
                if let d = quick_day(said.at(i + 1) ?? "", now) { chosen.put("d", d.iso()) }
                taken.put(i.to_text(), true)
                taken.put((i + 1).to_text(), true)
            } else if quick_day(w, now) != .none {
                if let d = quick_day(w, now) {
                    chosen.put("d", if next == "next" { d + Duration(7 * 86400) } else { d }.iso())
                }
                taken.put(i.to_text(), true)
                if next == "next" { taken.put((i - 1).to_text(), true) }
            }
        }
    }
    // The clock: "at 9", "9am", "15:30", "noon" or "midnight"; without `at` only a spelling that
    // is unmistakably a clock, so "5 things to do" keeps its five.
    let clock = Map<Int>()
    for i in at {
        if clock.get("s") == .none {
            let w = said.at(i) ?? ""
            if w == "at" and quick_clock(said.at(i + 1) ?? "", true) != .none {
                if let seconds = quick_clock(said.at(i + 1) ?? "", true) { clock.put("s", seconds) }
                taken.put(i.to_text(), true)
                taken.put((i + 1).to_text(), true)
            } else if quick_clock(w, false) != .none {
                if let seconds = quick_clock(w, false) { clock.put("s", seconds) }
                taken.put(i.to_text(), true)
            }
        }
    }
    // The length: "for 90 min", "for 2h", "for half an hour" or "for an hour".
    let length = Map<Int>()
    for i in at {
        if length.get("s") == .none and (said.at(i) ?? "") == "for" {
            if let minutes = quick_length(said, i) {
                length.put("s", minutes * 60)
                let second = said.at(i + 1) ?? ""
                let used = if second == "half" {
                    4
                } else if second == "an" or second == "a" {
                    3
                } else if unit_of(second) == "" { 3 } else { 2 }
                for n in [0, 1, 2, 3] {
                    if n < used { taken.put((i + n).to_text(), true) }
                }
            }
        }
    }
    let day = if let iso = chosen.get("d") { Date.parse(iso, near: now) ?? anchor } else { anchor }
    let seconds = if let s = clock.get("s") {
        s
    } else if tonight.get("on") == .none {
        next_quarter(now).time_of_day().seconds()
    } else { 20 * 3600 }
    let start = if day == now.day() and clock.get("s") == .none and tonight.get("on") == .none {
        quarter_on(now, now)
    } else {
        (Time.parse("{day.iso()}T00:00:00", near: now) ?? now) + Duration(seconds)
    }
    let end = start + Duration(length.get("s") ?? 3600)
    let kept = at.filter(i -> taken.get(i.to_text()) == .none).map(i -> words.at(i) ?? "")
    [kept.join(" ").trim(), start.wall("floating") ?? "", end.wall("floating") ?? ""]
}

/// The day `word` names, read from the day it is typed near: a weekday is the next one, or a day
/// as written (`2026-11-03`). Nothing for any other word.
fn quick_day(word: Text, now: Time) -> Option<Date> {
    if word.len() != 10 or word.slice(4, 5) != "-" or word.slice(7, 8) != "-" {
        if let want = quick_weekday(word) {
            let ahead = (want - weekday_of(now.day()) + 7) % 7
            return .some(now.day() + Duration(ahead * 86400))
        }
        return .none
    }
    Date.parse(word, near: now)
}

/// The weekday a word names, Monday zero: `mon`, `monday` and `mo` are all Monday.
fn quick_weekday(word: Text) -> Option<Int> {
    if word == "mon" or word == "monday" or word == "mo" {
        .some(0)
    } else if word == "tue" or word == "tuesday" or word == "tues" {
        .some(1)
    } else if word == "wed" or word == "wednesday" {
        .some(2)
    } else if word == "thu" or word == "thursday" or word == "thur" or word == "thurs" {
        .some(3)
    } else if word == "fri" or word == "friday" {
        .some(4)
    } else if word == "sat" or word == "saturday" {
        .some(5)
    } else if word == "sun" or word == "sunday" { .some(6) } else { .none }
}

/// A day's weekday, Monday zero.
fn weekday_of(day: Date) -> Int {
    let w = day.weekday()
    if w == .monday {
        0
    } else if w == .tuesday {
        1
    } else if w == .wednesday {
        2
    } else if w == .thursday {
        3
    } else if w == .friday { 4 } else if w == .saturday { 5 } else { 6 }
}

/// The time of day a word names, in seconds from midnight: `9am`, `9:30pm`, `15:30`, `noon`,
/// `midnight`, or an hour alone after `at`. Nothing when the word is no clock, and nothing for an
/// impossible one ("25:99"), which stays in the title.
fn quick_clock(word: Text, bare: Bool) -> Option<Int> {
    if word == "noon" or word == "midday" {
        return .some(12 * 3600)
    }
    if word == "midnight" {
        return .some(0)
    }
    let afternoon: Option<Bool> = if word.ends_with("pm") {
        .some(true)
    } else if word.ends_with("am") { .some(false) } else { .none }
    let rest = if afternoon != .none { word.slice(0, word.len() - 2) } else { word }
    let colon = rest.find(":")
    if let at = colon {
        let minutes_text = rest.slice(at + 1, rest.len())
        if minutes_text.len() != 2 {
            return .none
        }
        if let h = rest.slice(0, at).to_int(), m = minutes_text.to_int() {
            if h > 23 or m > 59 {
                return .none
            }
            return .some(twelve_hour(h, m, afternoon) * 3600 + m * 60)
        }
        return .none
    }
    if afternoon == .none and not bare {
        return .none
    }
    if let h = rest.to_int() {
        let hours = twelve_hour(h, 0, afternoon)
        if hours > 23 {
            return .none
        }
        return .some(hours * 3600)
    }
    .none
}

/// `hours` as a 24-hour clock: the afternoon after noon, and an hour alone after `at` taken in the
/// afternoon when it is one to six.
fn twelve_hour(hours: Int, minutes: Int, afternoon: Option<Bool>) -> Int {
    if afternoon == .some(true) and hours < 12 {
        hours + 12
    } else if afternoon == .some(false) and hours == 12 {
        0
    } else if afternoon == .none and minutes == 0 and hours >= 1 and hours <= 6 {
        hours + 12
    } else { hours }
}

/// The minutes a length starting at `for` (word `index`) names: "90 min", "2 hours", "2h",
/// "half an hour" or "an hour". Nothing for any other words.
fn quick_length(said: List<Text>, index: Int) -> Option<Int> {
    let second = said.at(index + 1) ?? ""
    if second == "half" {
        let article = said.at(index + 2) ?? ""
        let unit = said.at(index + 3) ?? ""
        if (article == "an" or article == "a") and hour_word(unit) {
            return .some(30)
        }
        return .none
    }
    if second == "an" or second == "a" {
        if hour_word(said.at(index + 2) ?? "") {
            return .some(60)
        }
        return .none
    }
    let unit = unit_of(second)
    if unit == "" {
        return minutes_of(amount_of(second), said.at(index + 2) ?? "")
    }
    minutes_of(amount_of(second), unit)
}

/// Whether a word is an hour: `h`, `hr`, `hrs`, `hour` or `hours`.
fn hour_word(word: Text) -> Bool {
    word == "h" or word == "hr" or word == "hrs" or word == "hour" or word == "hours"
}

/// How many minutes `amount` of `unit` is, rounded and kept to what a calendar holds; nothing for
/// any other unit or a length under a minute.
fn minutes_of(amount: Float, unit: Text) -> Option<Int> {
    let minutes = if unit == "min"
        or unit == "mins"
        or unit == "minute"
        or unit == "minutes"
        or unit == "m" {
        amount
    } else if hour_word(unit) {
        amount * 60.0
    } else {
        return .none
    }
    if minutes < 1.0 {
        return .none
    }
    .some(minutes.round().clamp(15, 1440))
}

/// Where the number at the start of `word` ends: the first letter or sign that is no digit and
/// no point.
fn number_end(word: Text) -> Int {
    let end = Map<Int>()
    let letters = word.split("")
    for i in letters.map((c, i) -> i) {
        let here = letters.at(i) ?? ""
        if end.get("e") == .none and not (digit_char(here) or here == ".") { end.put("e", i) }
    }
    end.get("e") ?? word.len()
}

/// Whether a one-letter text is a digit.
fn digit_char(c: Text) -> Bool {
    c != "" and "0123456789".contains(c)
}

/// The number a word starts with (`90` of `90min`), zero where it starts with none.
fn amount_of(word: Text) -> Float {
    word.slice(0, number_end(word)).to_float() ?? 0.0
}

/// The unit a word ends with after its number (`min` of `90min`); empty where it holds none.
fn unit_of(word: Text) -> Text {
    word.slice(number_end(word), word.len())
}

/// Makes an event of the hours dragged across, from where the drag began to where it ended.
action new_between(c: Calendars, start: Time, end: Time) -> Event uses time (label: "New event") {
    require end > start "A drag goes forward in time"
    let minutes = (end - start).seconds() / 60
    new_event(c, at: .some(start), minutes: .some(if minutes < 15 { 15 } else { minutes }))
}

/// Moves an event where it was dropped: a day chip moves to that day keeping its time of day,
/// and an hour moves to the hour it was dropped at. A repeating event waits for its own answer.
action dropped(e: Event, start: Time, place: Text) uses time (group: "Change", label: "Move") {
    if e.recurrence == "" {
        if place == "month" { move_to_day(e, start.day()) } else { change_start(e, start) }
    }
}

/// Ends an event where its edge was dropped. A repeating event waits for its own answer.
action ended(e: Event, end_at: Time) uses time (group: "Change", label: "Resize") {
    if e.recurrence == "" { change_end(e, end_at) }
}

/// Files an event under a project, or files it under none.
action file_event(e: Event, p: Option<Project>) (group: "Change", label: "Project", icon: .folder) {
    e.filed_under = p
}

/// Sets the colour an event is drawn in.
action set_event_color(e: Event, color: Color) (group: "Change", icon: .palette, label: "Colour") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.color = color_name(color)
}

/// Takes an event's own colour off: it is drawn in its calendar's.
action clear_event_color(e: Event) (group: "Change", icon: .x, label: "Its calendar's colour") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.color = ""
}

/// Sets the colour a calendar is drawn in.
action set_calendar_color(k: Calendar, color: Color) (icon: .palette, label: "Colour") {
    k.color = color_name(color)
}

/// Sets the categories an event is filed under in its person's words.
action set_categories(e: Event, categories: List<Text>) (
    group: "Change",
    label: "Categories",
    icon: .tag,
) {
    require files_for(e, invoker) "Its person invites others to that entry, so its person files it: filing rewrites it on the server, which would write to them"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    for old in e.categories.map(c -> c) {
        e.categories.remove(old)
    }
    for c in categories {
        e.categories.add(c)
    }
}

/// Sets the zone an event's wall times are read in: `Europe/Berlin`, `UTC`, or `floating` for
/// the same time of day everywhere.
action set_zone(e: Event, zone: Text) uses time (
    group: "Change",
    icon: .globe,
    label: "Time zone",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require zone.trim() != "" "A zone is floating, UTC, or a name such as Europe/Berlin"
    require Time.from_wall(zone.trim(), "1970-01-01T00:00:00") != .none "That is not a time zone this build knows"
    e.timezone = zone.trim()
}

/// Files an event under one more category.
action add_category(e: Event, category: Text) (
    group: "Change",
    icon: .tag,
    label: "Add a category",
) {
    require files_for(e, invoker) "Its person invites others to that entry, so its person files it: filing rewrites it on the server, which would write to them"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require category.trim() != "" "A category is a few words"
    e.categories.add(category.trim())
}

/// Takes a category off an event.
action remove_category(e: Event, category: Text) (
    group: "Change",
    icon: .x,
    label: "Remove a category",
) {
    require files_for(e, invoker) "Its person invites others to that entry, so its person files it: filing rewrites it on the server, which would write to them"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.categories.remove(category)
}

/// Makes someone the organiser of an event.
action organize(e: Event, who: Text) (
    group: "Change",
    label: "Organiser",
    did: "changed the organiser",
    icon: .user,
    shows: [e.title, (who, .addresses), (guests(e), .addresses)],
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.organizer = who
}

/// Reminds the people coming when each date of the event starts. A whole-day event is told of
/// at nine that morning.
action remind_at_start(e: Event) uses time (label: "At the start", icon: .bell, group: "Remind") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.remind_min = 0
    e.remind = reminder_at(e, 0, now) ?? Time("1970-01-01T00:00:00Z")
}

/// Reminds them a given number of minutes before each date of it starts.
action remind_before(e: Event, minutes: Int) uses time (
    label: "Before",
    icon: .bell,
    group: "Remind",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require minutes >= 0 "A reminder is before the start"
    e.remind_min = minutes
    e.remind = reminder_at(e, minutes, now) ?? Time("1970-01-01T00:00:00Z")
}

/// Tells nobody, once more.
action remind_off(e: Event) (label: "No reminder", icon: .bell_off, group: "Remind") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.remind_min >= 0 "It has no reminder"
    e.remind_min = -1
    e.remind = Time("1970-01-01T00:00:00Z")
}

/// Repeats an event, its rule in iCalendar's words, how often, and where it ends.
action repeat_rule(
    e: Event,
    how: Repeat,
    every: Int = 1,
    weekdays: List<Text> = [],
    until: Option<Date> = .none,
    count: Option<Int> = .none,
) (group: "Repeat", icon: .repeat, label: "Custom repeat") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.repeat = how
    e.recurrence_every = every
    for old in e.recurrence_weekdays.map(d -> d) {
        e.recurrence_weekdays.remove(old)
    }
    for d in weekdays {
        e.recurrence_weekdays.add(d)
    }
    e.recurrence_until = until
    e.recurrence_count = count
    e.recurrence = frequency_of(e)
}

/// Repeats an event on chosen days of the week from the day it stands on.
action repeat_weekdays(e: Event, days: List<Text>) (
    group: "Repeat",
    icon: .repeat,
    label: "Every week on",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require not days.is_empty() "Choose the days it repeats on"
    repeat_rule(e, .weekdays, weekdays: days)
}

/// Without BYDAY a weekly event still repeats on the weekday it starts on.
fn selected_weekdays(e: Event) -> List<Text> {
    if e.repeat == .weekly and e.recurrence_weekdays.is_empty() {
        let codes = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        [codes.at(weekday_of(e.day)) ?? "MO"]
    } else { e.recurrence_weekdays }
}

/// Adds a weekday to a weekly repeat, or takes it off: the days chosen are the rule's days,
/// and the repeat keeps the day it ends on, if it ends on one.
action toggle_weekday(e: Event, day: Text) (
    group: "Repeat",
    icon: .repeat,
    label: "Repeat on this day",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require not selected_weekdays(e).contains(day) or selected_weekdays(e).len() > 1 "An event repeats on at least one day"
    let selected = selected_weekdays(e)
    let kept = selected.filter(d -> d != day)
    let days = if kept.len() == selected.len() { kept + [day] } else { kept }
    repeat_rule(
        e,
        .weekdays,
        every: e.recurrence_every,
        weekdays: days,
        until: e.recurrence_until,
        count: e.recurrence_count,
    )
}

/// Stops an event repeating from the day it stands on.
action repeat_off(e: Event) (group: "Repeat", icon: .x, label: "Does not repeat") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.recurrence != "" "It does not repeat"
    e.recurrence = ""
    e.repeat = .none
    e.recurrence_every = 1
    for d in e.recurrence_weekdays.map(x -> x) {
        e.recurrence_weekdays.remove(d)
    }
    e.recurrence_until = .none
    e.recurrence_count = .none
}

/// Skips one date of a repeating event.
action skip_date(e: Event, day: Date) (group: "Repeat", icon: .calendar, label: "Skip this date") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.recurrence != "" "It does not repeat"
    e.exdates.add(day.iso())
}

/// Gives a skipped date of a repeating event back.
action restore_date(e: Event, day: Date) (
    group: "Repeat",
    icon: .calendar,
    label: "Restore this date",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    applies not e.exdates.is_empty() "No skipped dates to restore"
    e.exdates.remove(day.iso())
}

/// Adds a task to the inbox or to a project.
action new_task(
    c: Calendars,
    p: Option<Project> = .none,
    due: Option<Date> = .none,
    title: Text = "",
) -> Task (icon: .plus, label: "New task", key: "Ctrl+Shift+N") {
    let task = c.tasks.insert(Task(title: title, due: due, project: p))
    task
}

/// Checks a task off, or opens it again.
action check_task(t: Task, done: Bool = not t.done) (
    label: if done { "Complete" } else { "Reopen" },
    icon: .check,
    on: t.done,
) {
    t.done = done
}

/// Sets the day a task is due by.
action due_task(t: Task, due: Option<Date>) uses time (label: "Pick date", icon: .calendar) {
    t.due = due
}

/// Makes a task due today.
action due_task_today(t: Task) uses time (label: "Today", icon: .star, group: "Due") {
    t.due = today
}

/// Makes a task due tomorrow.
action due_task_tomorrow(t: Task) uses time (label: "Tomorrow", icon: .calendar, group: "Due") {
    t.due = today + 1d
}

/// Makes a task due at the start of next week.
action due_task_next_week(t: Task) uses time (label: "Next week", icon: .calendar, group: "Due") {
    t.due = today.start_of_week() + 1w
}

/// Clears the day a task is due by.
action due_task_clear(t: Task) (label: "No date", group: "Due") {
    require t.due != .none "It has no date"
    t.due = .none
}

/// Sets how much a task matters.
action set_task_priority(t: Task, priority: Priority) (icon: .flag, label: "Priority") {
    t.priority = priority
}

/// Files a task under a project, or under none for the inbox.
action file_task(t: Task, p: Option<Project>) (label: "Project", icon: .folder) {
    t.project = p
}

/// Adds a step under a task, in its project, and opens the task if it was done: there is work
/// under it now.
action add_step(c: Calendars, t: Task, title: Text) -> Task (
    label: "Add a step",
    icon: .list_tree,
) {
    let made = c.tasks.insert(Task(title: title, project: t.project, parent: t))
    if t.done {
        t.done = false
    }
    made
}

/// Deletes a task and the steps under it.
destructive action remove_task(c: Calendars, t: Task) (icon: .trash, label: "Delete task") {
    for x in c.tasks.descendants(t, .parent) {
        c.tasks.remove(x)
    }
    c.tasks.remove(t)
}

/// Starts a project.
action new_project(c: Calendars, name: Text = "") -> Project (
    icon: .folder_plus,
    label: "New project",
) {
    let made = c.projects.insert(Project(name: std.say("New project"), order: c.projects.len()))
    if name.trim() != "" {
        made.name = name.trim()
    }
    made
}

/// Sets the colour a project is drawn in.
action set_project_color(p: Project, color: Color) (icon: .palette, label: "Colour") {
    p.color = color
}

/// Moves a project one place earlier or later among the projects.
action move_project(c: Calendars, p: Project, up: Bool) (icon: .arrow_up, label: "Move") {
    let ordered = c.projects.sort_by(x -> x.order)
    let at = ordered.index_of(p) ?? 0
    let other_at = if up { at - 1 } else { at + 1 }
    if let other = ordered.at(other_at) {
        let mine = p.order
        p.order = other.order
        other.order = mine
    }
}

/// Renames a project.
action rename_project(p: Project, name: Text) {
    p.name = name
}

/// Deletes a project; its events and tasks go back to none.
destructive action remove_project(c: Calendars, p: Project) (
    icon: .trash,
    label: "Delete project",
) {
    for e in c.events.filter(e -> e.filed_under == .some(p)) {
        e.filed_under = .none
    }
    for t in c.tasks.filter(t -> t.project == .some(p)) {
        t.project = .none
    }
    c.projects.remove(p)
}

/// The date of a series that stands apart, if one does: the event filed under the series for
/// that date.
fn apart(e: Event, at: Time) -> Option<Event> {
    let wall = at.wall(zone_of(e)) ?? ""
    calendar.events.matching(Event.recurrence_of(e)).find(o -> o.original_start == wall)
}

/// Moves one date of a repeating event: an event of its own stands in its place and the series
/// keeps every other date.
action move_occurrence(e: Event, at: Time, start: Time, end: Time) uses time (
    group: "Repeat",
    icon: .calendar,
    label: "Only this event",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.recurrence != "" "It does not repeat"
    let zone = zone_of(e)
    let day = start.day()
    let start_wall = start.wall(zone) ?? e.start
    let end_wall = end.wall(zone) ?? e.end
    let from_wall = at.wall(zone) ?? e.start
    if let o = apart(e, at) {
        o.start = start_wall
        o.end = end_wall
        o.day = day
        o.end_day = end_day_of(e.all_day, Date.parse(end_wall, near: now) ?? today)
    } else {
        let made = calendar.events.insert(
            Event(
                title: e.title,
                start: start_wall,
                end: end_wall,
                all_day: e.all_day,
                timezone: e.timezone,
                location: e.location,
                notes: e.notes,
                calendar: e.calendar,
                color: e.color,
                filed_under: e.filed_under,
                recurrence_of: .some(e),
                original_start: from_wall,
                day: day,
                end_day: end_day_of(e.all_day, Date.parse(end_wall, near: now) ?? today),
            ),
        )
        for c in e.categories.map(x -> x) {
            made.categories.add(c)
        }
    }
}

/// Cancels one date of a repeating event.
action cancel_occurrence(e: Event, at: Time) uses time (
    group: "Repeat",
    icon: .x,
    label: "Cancel this date",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.recurrence != "" "It does not repeat"
    let zone = zone_of(e)
    let wall = at.wall(zone) ?? e.start
    let from_wall = wall
    if let o = apart(e, at) {
        o.cancelled = true
    } else {
        calendar.events.insert(
            Event(
                title: e.title,
                start: wall,
                end: wall,
                timezone: e.timezone,
                calendar: e.calendar,
                recurrence_of: .some(e),
                original_start: from_wall,
                cancelled: true,
                day: Date.parse(wall, near: now) ?? today,
                end_day: Date.parse(wall, near: now) ?? today,
            ),
        )
    }
}

/// Gives a cancelled or moved date of a series back.
destructive action restore_occurrence(e: Event, at: Time) (
    group: "Repeat",
    icon: .undo_2,
    label: "Restore this date",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    applies not calendar.events.matching(Event.recurrence_of(e)).is_empty() "No changed dates to restore"
    if let o = apart(e, at) { calendar.events.remove(o) }
}

/// Moves a repeating event from one date on: the series ends the day before, and a new one
/// begins where it was moved to, with every date after it.
action move_following(e: Event, at: Time, start: Time, end: Time) uses time (
    group: "Repeat",
    icon: .arrow_right,
    label: "This and following events",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.recurrence != "" "It does not repeat"
    let zone = zone_of(e)
    let start_wall = start.wall(zone) ?? e.start
    let end_wall = end.wall(zone) ?? e.end
    let cut = at.day() - 1d
    let last = e.recurrence_until
    e.recurrence_until = .some(cut)
    e.recurrence_count = .none
    let made = calendar.events.insert(
        Event(
            title: e.title,
            start: start_wall,
            end: end_wall,
            all_day: e.all_day,
            timezone: e.timezone,
            location: e.location,
            notes: e.notes,
            recurrence: e.recurrence,
            recurrence_every: e.recurrence_every,
            recurrence_until: last,
            calendar: e.calendar,
            color: e.color,
            filed_under: e.filed_under,
            organizer: e.organizer,
            day: start.day(),
            end_day: end_day_of(e.all_day, Date.parse(end_wall, near: now) ?? today),
        ),
    )
    for c in e.categories.map(x -> x) {
        made.categories.add(c)
    }
    for d in e.recurrence_weekdays.map(x -> x) {
        made.recurrence_weekdays.add(d)
    }
    // The tail is the new series, so the date it was moved to is not also the old one's.
    skip_date(e, at.day())
}

/// Repeats an event every day, week, month or year from the day it stands on, on the days
/// chosen of a week, and no longer on the days it named before.
action repeat(e: Event, how: Repeat) (
    group: "Repeat",
    icon: .repeat,
    label: "Repeat",
    settles: e.repeat,
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    repeat_rule(e, how)
}

/// How often it repeats, in the unit it repeats in: every two weeks is 2.
action repeat_every(e: Event, every: Int) (group: "Repeat", icon: .repeat, label: "How often") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require every >= 1 "It repeats at least once"
    repeat_rule(
        e,
        e.repeat,
        every: every,
        until: e.recurrence_until,
        count: e.recurrence_count,
        weekdays: e.recurrence_weekdays,
    )
}

/// The last day it repeats by, or none for a series that does not end.
action repeat_until(e: Event, until: Option<Date>) (
    group: "Repeat",
    icon: .calendar,
    label: "Repeat until",
    settles: e.recurrence_until,
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    repeat_rule(
        e,
        e.repeat,
        every: e.recurrence_every,
        until: until,
        count: e.recurrence_count,
        weekdays: e.recurrence_weekdays,
    )
}

/// The last day it repeats by, as the day a moment names.
action repeat_until_at(e: Event, at: Time) uses time (
    group: "Repeat",
    icon: .calendar,
    label: "Repeat until",
) {
    repeat_until(e, .some(at.day()))
}

/// How many times it repeats in all, or none for a series that does not end.
action repeat_count(e: Event, count: Option<Int>) (group: "Repeat", icon: .hash, label: "Times") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    repeat_rule(
        e,
        e.repeat,
        every: e.recurrence_every,
        until: e.recurrence_until,
        count: count,
        weekdays: e.recurrence_weekdays,
    )
}

/// Repeats an event as many times as the person typed.
action repeat_count_text(e: Event, typed: Text) (group: "Repeat", icon: .hash, label: "Times") {
    require typed.trim().to_int() != .none "How many times it repeats is a number"
    repeat_count(e, .some(typed.trim().to_int() ?? 1))
}

/// Repeats an event how often the person typed, in the unit it repeats in: 2 for every other.
action repeat_every_text(e: Event, typed: Text) (
    group: "Repeat",
    icon: .repeat,
    label: "How often",
) {
    require typed.trim().to_int() != .none "How often it repeats is a number: 2 for every other"
    repeat_every(e, typed.trim().to_int() ?? 1)
}

/// Stands the window on the day a moment names.
action go_to_day(c: Calendars, at: Time) uses time (icon: .calendar, label: "Show this day") {
    c.anchor_at = at
}

/// Shows the day before.
action previous_day(c: Calendars) (icon: .chevron_left, label: "Previous day", group: "Window") {
    c.anchor_at = c.anchor_at - 1d
}

/// Shows the day after.
action next_day(c: Calendars) (icon: .chevron_right, label: "Next day", group: "Window") {
    c.anchor_at = c.anchor_at + 1d
}

/// Shows today, in whichever view the window shows: the day, the week and the month it stands in.
action show_today(c: Calendars) uses time (
    icon: .calendar,
    label: "Today",
    group: "Window",
    key: "T",
) {
    c.anchor_at = midnight(today, now)
}

/// Renames an event: what a person types in its title, and what an agent calls to write it.
action rename_event(e: Event, title: Text) (
    group: "Edit",
    icon: .pencil,
    label: "Rename",
    did: "renamed an event",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require title.trim() != "" "An event is called something"
    e.title = title.trim()
}

/// Changes where an event happens.
action relocate(e: Event, location: Text) (
    group: "Edit",
    icon: .map_pin,
    label: "Change place",
    did: "changed where an event is",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.location = location.trim()
}

/// Makes an event take whole days rather than hours: it runs from the midnight of its first day
/// to the midnight after its last. What the All day switch on its page does, and what an agent
/// calls to do the same.
action make_all_day(e: Event) uses time (
    group: "Edit",
    icon: .sun,
    label: "Make it all day",
    did: "made an event all day",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require not e.all_day "It takes whole days already"
    let last = Date.parse(e.end, near: now) ?? e.day
    let end_day = if last < e.day { e.day } else { last }
    let after = end_day + 1d
    // A calendar keeps a moment as its ISO wall time: a day read the person's way ("Jun 30")
    // beside a time would be no moment at all.
    e.start = "{e.day.iso()}T00:00:00"
    e.end = "{after.iso()}T00:00:00"
    e.end_day = end_day
    e.all_day = true
}

/// Gives an all-day event its hours back: it starts at nine and ends at ten on its first day,
/// where the person sets them again.
action give_hours(e: Event) uses time (
    group: "Edit",
    icon: .clock,
    label: "Give it its hours",
    did: "gave an event its times",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.all_day "It has its hours already"
    let last = if e.end_day < e.day { e.day } else { e.end_day }
    e.start = "{e.day.iso()}T09:00:00"
    e.end = "{last.iso()}T10:00:00"
    e.end_day = last
    e.all_day = false
}

/// Asks each account's server for its calendars now, so what it holds comes in as it does when
/// the server is heard from. A workspace with no account says where one is added.
action sync(c: Calendars) (icon: .refresh, label: "Sync calendars") {
    if c.accounts.is_empty() {
        notice(std.say("No calendar accounts yet. Add one in Settings."), kind: .warning)
        return
    }
    for k in c.calendars {
        sync_calendar(k)
    }
}

/// Asks the account whose server holds a calendar for what it holds now.
action sync_calendar(k: Calendar) (icon: .refresh, label: "Sync this calendar") {
    if k.account != "" { outside("caldav.check", k.account) }
}

/// Asks one account's server for its calendars now: what "Sync again" over its notice does.
action sync_account(a: Account) (icon: .refresh, label: "Sync again") {
    outside("caldav.check", a.key)
}

/// Keeps a calendar out of the person's window: its events leave the week, the month and the
/// agenda, and its name says it is hidden, until it is shown again.
action hide_calendar(c: Calendars, k: Calendar) (
    icon: .eye_off,
    label: "Hide {k.name}",
    did: "kept a calendar out of the window",
) {
    // Their record is made the first time they keep a calendar out, and their word is the only
    // one that writes it.
    let d = c.displays.first() ?? c.displays.insert(Display())
    d.hidden = kept_out(d.hidden, k.id())
}

/// Shows a calendar in the person's window again.
action show_calendar(c: Calendars, k: Calendar) (
    icon: .eye,
    label: "Show {k.name}",
    did: "showed a calendar in the window",
) {
    require hidden_list(hidden_ids(c)).contains(k.id()) "It is shown already"
    let d = c.displays.first() ?? c.displays.insert(Display())
    d.hidden = shown_again(d.hidden, k.id())
}

/// Shows every hidden calendar in the person's window again.
action show_all_calendars(c: Calendars) (
    icon: .eye,
    label: "Show all calendars",
    did: "showed all calendars in the window",
) {
    let d = c.displays.first() ?? c.displays.insert(Display())
    d.hidden = ""
}

/// Which calendars the person's window keeps out, as their ids: empty for a window that keeps
/// none out.
fn hidden_ids(c: Calendars) -> Text {
    if let d = c.displays.first() { d.hidden } else { "" }
}

/// Adds a calendar of the workspace's own.
action new_calendar(c: Calendars) -> Calendar (icon: .calendar, label: "New calendar") {
    c.calendars.insert(Calendar(name: std.say("New calendar")))
}

/// Renames a calendar.
action rename_calendar(k: Calendar, name: Text) {
    k.name = name
}

/// Copies an event beside it: what it is called, when it is, where it is and who is coming, as
/// a new entry of its calendar, with no dates of a series behind it.
action duplicate(e: Event) -> Event (group: "Edit", icon: .copy, label: "Duplicate") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    let made = calendar.events.insert(copied(e))
    for g in e.attendees {
        made.attendees.insert(
            Attendee(name: g.name, email: g.email, status: g.status, role: g.role),
        )
    }
    for c in e.categories {
        made.categories.add(c)
    }
    for d in e.recurrence_weekdays {
        made.recurrence_weekdays.add(d)
    }
    for d in e.exdates {
        made.exdates.add(d)
    }
    made
}

/// An event's fields as the copy of it starts: everything but the ids its server knows it by,
/// its dates of a series standing apart, and the collections filled beside it.
fn copied(e: Event) -> Event {
    Event(
        title: e.title,
        start: e.start,
        end: e.end,
        all_day: e.all_day,
        timezone: e.timezone,
        location: e.location,
        notes: e.notes,
        body: e.body,
        recurrence: e.recurrence,
        repeat: e.repeat,
        recurrence_every: e.recurrence_every,
        recurrence_until: e.recurrence_until,
        recurrence_count: e.recurrence_count,
        day: e.day,
        end_day: e.end_day,
        color: e.color,
        filed_under: e.filed_under,
        organizer: e.organizer,
        calendar: e.calendar,
        remind: e.remind,
        remind_min: e.remind_min,
    )
}

/// Throws away an event nothing was written in yet: what a person's New event leaves when they
/// decide against it.
destructive action discard_draft(e: Event) (icon: .trash, label: "Discard this event") {
    // Only an event nothing was written in has a draft to let go: one with words is the
    // person's work, and deleting it is Delete event.
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require pristine(e) "The event has something in it"
    applies pristine(e) "The event has something in it"
    calendar.events.remove(e)
}

/// Whether nothing was put in an event since it was made: its title, its place, its notes and
/// its body are empty, and nobody was invited to it.
fn pristine(e: Event) -> Bool {
    e.title.trim() == ""
        and e.location.trim() == ""
        and e.notes.trim() == ""
        and e.body.markdown.trim() == ""
        and e.attendees.is_empty()
        and e.categories.is_empty()
        and e.filed_under == .none
        and e.organizer == ""
        and e.recurrence == ""
        and e.remind_min == -1
        and e.key == ""
}

/// Moves an event to a day, keeping the time of day it starts and how long it lasts, and its
/// reminder at the same distance from its start.
action move_to_day(e: Event, day: Date) uses time (group: "Days", settles: e.day) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.day != day "It is on that day already"
    // The whole event moves by the days between the day it stood on and the day it goes to: a
    // span keeps its length, and an all-day one keeps its last day.
    let from = Date.parse(e.start, near: now) ?? e.day
    let ends_on = Date.parse(e.end, near: now) ?? from
    let shift = day - from
    e.start = wall_moved(e.start, day)
    e.end = wall_moved(e.end, ends_on + shift)
    e.day = day
    e.end_day = end_day_of(e.all_day, Date.parse(e.end, near: now) ?? today)
    // The reminder follows the date it is of, so one moved into the future rings where it now
    // stands.
    if e.remind_min >= 0 {
        e.remind = reminder_at(e, e.remind_min, now) ?? Time("1970-01-01T00:00:00Z")
    }
}

/// Moves an event to the day a moment names, keeping the time of day it starts.
action change_day(e: Event, at: Time) uses time (group: "Days") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    move_to_day(e, at.day())
}

/// The picker edits the clock printed beside the day. Resolve those digits
/// on the current event day in the zone named above the two fields.
fn picked_clock(e: Event, at: Time, ending: Bool) -> Option<Time> {
    let day = if ending { e.end_day } else { e.day }
    let wall = wall_moved(at.wall("floating") ?? "", day)
    Time.from_wall(zone_of(e), wall)
}

action change_clock(e: Event, at: Time, ending: Bool) uses time (
    group: "Days",
    did: "changed the time",
) {
    require picked_clock(e, at, ending) != .none "That time does not exist in this time zone"
    if let picked = picked_clock(e, at, ending) {
        if ending { change_end(e, picked) } else { change_start(e, picked) }
    }
}

/// Sets the time of day an event starts, its end keeping how long it lasts. A day the moment
/// names is the day it moves to.
action change_start(e: Event, at: Time) uses time (group: "Days", did: "changed the start time") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    let zone = zone_of(e)
    let length = ends(e) - starts(e)
    e.start = at.wall(zone) ?? e.start
    e.end = (at + length).wall(zone) ?? e.end
    // The day is the wall's own, where the event's zone reads it.
    e.day = Date.parse(e.start, near: now) ?? today
    e.end_day = end_day_of(e.all_day, Date.parse(e.end, near: now) ?? today)
    // The telling moves with the moment it is of.
    if e.remind_min >= 0 {
        e.remind = reminder_at(e, e.remind_min, now) ?? Time("1970-01-01T00:00:00Z")
    }
}

/// Sets when an event ends.
action change_end(e: Event, at: Time) uses time (group: "Days", did: "changed the end time") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require at > starts(e) "An event ends after it starts"
    e.end = at.wall(zone_of(e)) ?? e.end
    e.end_day = end_day_of(e.all_day, Date.parse(e.end, near: now) ?? today)
}

/// Ends an event on the day a moment names, keeping the time of day it ends at: a day after the
/// one it starts on makes it run through every day between, and a whole-day event ends at the
/// midnight after its last day, which is the day it shows on.
action move_end_day(e: Event, at: Time) uses time (group: "Days", did: "changed the end date") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    end_on_day(e, at.day())
}

/// Ends an event on a day, keeping the time of day it ends at, as `move_end_day` does with the
/// day a moment names.
action end_on_day(e: Event, end_day: Date) uses time (
    group: "Days",
    settles: e.end_day,
    did: "changed the end date",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require end_day >= (Date.parse(e.start, near: now) ?? today) "An event does not end before it starts"
    require e.all_day or wall_moved(e.end, end_day) > e.start "An event ends after it starts"
    let ends_on = if e.all_day { end_day + 1d } else { end_day }
    e.end = wall_moved(e.end, ends_on)
    e.end_day = end_day_of(e.all_day, ends_on)
}

/// Files an event under a calendar the person picks.
action file_in(e: Event, k: Calendar) (group: "Calendar", label: "Calendar", icon: .calendar) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require e.calendar != .some(k) "It is in that calendar already"
    e.calendar = k
}

/// Moves an event to a calendar, or gives it a colour of its own, or both: what "Move to
/// calendar" does with the calendar and colour the person chose.
action move_to_calendar(e: Event, k: Option<Calendar> = .none, color: Option<Color> = .none) (
    group: "Calendar",
    icon: .calendar,
    label: "Move to calendar",
) {
    if let calendar = k { file_in(e, calendar) }
    if let chosen = color { set_event_color(e, chosen) }
}

/// Whether an event rescheduled to `start` and `end` would end at or after it starts, each
/// time read on the event's own wall.
fn ends_after_start(e: Event, start: Time, end: Time) -> Bool {
    let zone = zone_of(e)
    (end.wall(zone) ?? e.end) >= (start.wall(zone) ?? e.start)
}

/// Moves an event to a new start and a new end at once: the length and the day follow, as they
/// do when either ends alone is changed.
action reschedule(e: Event, start: Time, end: Time) uses time (
    group: "Days",
    label: "Reschedule",
    did: "rescheduled the event",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require ends_after_start(e, start, end) "An event cannot end before it starts"
    let zone = zone_of(e)
    let begins = start.wall(zone) ?? e.start
    let ends_at = end.wall(zone) ?? e.end
    e.start = begins
    e.end = ends_at
    e.day = Date.parse(e.start, near: now) ?? today
    e.end_day = end_day_of(e.all_day, Date.parse(e.end, near: now) ?? today)
    if e.remind_min >= 0 {
        e.remind = reminder_at(e, e.remind_min, now) ?? Time("1970-01-01T00:00:00Z")
    }
}

/// Invites someone to an event, by the name and address the person gives.
action invite(e: Event, name: Text, email: Text) -> Attendee (
    group: "Guests",
    icon: .user_plus,
    label: "Invite",
    did: "invited {name}",
    shows: [e.title, (e.organizer, .addresses), (guests(e), .addresses), name, (email, .addresses)],
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require email.trim().contains("@") "That is not an email address"
    require not e.attendees.any(g -> g.email == email.trim()) "They are coming already"
    e.attendees.insert(Attendee(name: name.trim(), email: email.trim()))
}

/// Records someone's answer to an invitation: `accepted`, `declined` or `tentative`.
action answer(e: Event, g: Attendee, status: Text) (
    group: "Guests",
    icon: .check,
    label: "Answer",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    require status == "accepted" or status == "declined" or status == "tentative" "An answer is accepted, declined or maybe"
    g.status = status
}

/// Answers the person's own invitation to an account's event, telling the organiser through the
/// account's server: what settles the reply the invitation asked for.
action answer_and_tell(e: Event, g: Attendee, said: Text) (
    group: "Guests",
    icon: .check,
    label: "Answer the invitation",
) {
    require own_guest(e, g) "Only your own invitation is answered at the server"
    answer(e, g, said)
    if let k = e.calendar {
        if let a = calendar.accounts.find(a -> a.key == k.account) {
            outside("caldav.answer", (a.key, e.key, g.email, said))
        }
    }
}

/// Takes someone off an event's guests: nothing is sent to them.
action uninvite(e: Event, g: Attendee) (group: "Guests", icon: .x, label: "Remove guest") {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    e.attendees.remove(g)
}

/// Starts a message inviting a guest, the event's calendar invitation carried beside it: what Mail
/// shows the person, to read and send. Nothing is sent by this.
action invite_by_mail(e: Event, g: Attendee) (
    group: "Guests",
    icon: .mail,
    label: "Invite by mail",
) {
    // Mail prepares the invitation, and a workspace with no mailbox to send it from says so
    // here rather than leaving the press with nothing of its own to show.
    require not mail.mail.accounts.is_empty() "Add a mail account in Settings first"
    mail.prepare_calendar_invitation(
        mail.mail,
        g.email,
        std.say("Invitation: {e.title}"),
        std.say(
            "You are invited to {e.title} on {e.day} at {e.start}. The attached calendar invitation holds the details.",
        ),
        invitation(e, g),
    )
}

/// Tells the people coming that a date of an event starts, once for each date of it.
trigger ring(e: Event) at e.remind: ring_due(e)

/// Rings an event's reminder when its moment comes: the people it concerns are told of the date
/// it names, and the reminder moves on to the next date of the series. Nothing for an event that
/// has none.
action ring_due(e: Event) uses notify, time (group: "Notify") {
    if e.remind != Time("1970-01-01T00:00:00Z") {
        let at = e.remind + Duration(if e.remind_min > 0 { e.remind_min } else { 0 } * 60)
        tell(e, at)
        e.remind = reminder_at(e, e.remind_min, now) ?? Time("1970-01-01T00:00:00Z")
    }
}

/// Tells the people coming that a date of an event starts, once, and clears its reminder.
action remind_now(e: Event) uses notify, time (group: "Notify") {
    require e.remind != Time("1970-01-01T00:00:00Z") "It has no reminder"
    tell(e, e.remind + Duration(if e.remind_min > 0 { e.remind_min } else { 0 } * 60))
    e.remind = Time("1970-01-01T00:00:00Z")
    e.remind_min = -1
}

/// A repeated meeting keeps its length, starting at this occurrence.
fn event_hours(e: Event, at: Time) -> Text {
    if e.all_day {
        std.say("All day")
    } else {
        "{at.clock()} – {(at + (ends(e) - starts(e))).clock()}"
    }
}

/// Tells the people an event concerns that the date starting at `at` begins: what it is called,
/// its hours or that it takes the whole day, and where it is. The workspace's members are told
/// by a notification; a guest is an address, so the connected mail account sends them each a
/// short note. With no mail account connected the event itself says they were not told.
action tell(e: Event, at: Time) uses notify, time (
    group: "Notify",
    icon: .bell,
    label: "Tell the people coming",
) {
    let when = event_hours(e, at)
    let body = if e.location.trim() == "" { when } else { "{when}\n{e.location.trim()}" }
    for who in reminded(e) {
        notify(to: who, title: e.title, body: body, opens: e)
    }
    if not e.attendees.is_empty() {
        if mail.mail.accounts.is_empty() {
            let said = std.say("No mail account is connected, so the guests were not told.")
            if e.notes.find(said) == .none {
                e.notes = if e.notes.trim() == "" { said } else { "{e.notes}\n{said}" }
            }
        } else {
            for g in e.attendees {
                let note = mail.prepare_calendar_invitation(
                    mail.mail,
                    g.email,
                    std.say("Reminder: {e.title}"),
                    std.say("A reminder that {e.title} is at {when}."),
                    invitation(e, g),
                )
                mail.send(note)
            }
        }
    }
}

/// Who a reminder tells: the person whose entry it is, and for an entry no person made — one a
/// server holds, or an agent wrote — the workspace's people, since the calendar is theirs.
fn reminded(e: Event) -> List<Actor> {
    if let made = created(e) {
        if made.who.kind() == .person {
            return [made.who]
        }
    }
    workspace.members.people.filter(p -> p.kind() == .person)
}

/// The instant the reminder of an event's next date falls after `after`: the first date of it
/// that starts later than the telling, less `minutes`. Nothing for an event whose dates are all
/// behind it.
fn reminder_at(e: Event, minutes: Int, since: Time) -> Option<Time> {
    let dates: List<Time> = if e.recurrence == "" {
        [starts(e)]
    } else {
        meets(e, since.day(), since.day() + 400d)
    }
    dates.map(at -> telling_at(e, at) - Duration(minutes * 60)).find(ring -> ring > since)
}

/// When the people coming are told that the date starting at `at` begins: the moment it starts,
/// and nine in the morning of the day itself for a date that takes the whole day.
fn telling_at(e: Event, at: Time) -> Time {
    if e.all_day {
        let day = at.day_in(zone_of(e))
        Time.from_wall(zone_of(e), "{day.iso()}T09:00:00") ?? at
    } else { at }
}

/// Goes to the week an event is on.
action go_to(e: Event) uses time (icon: .calendar, label: "Show in calendar") {
    calendar.anchor_at = midnight(e.day.start_of_week(), now)
}

/// Deletes an event. Its calendar is the window's, so the action is offered on the event itself:
/// its page's "…" holds it beside everything else done to the event.
destructive action remove(e: Event) (
    group: "Delete",
    icon: .trash,
    label: "Delete event",
    key: "Delete",
) {
    require changes_for(e, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require writable(e) "This calendar is connected for reading only, so nothing in it is changed"
    calendar.events.remove(e)
}

/// The window shows the week before.
action previous_week(c: Calendars) (icon: .chevron_left, label: "Previous week", group: "Window") {
    c.anchor_at = c.anchor_at - 1w
}

/// The window shows the week after.
action next_week(c: Calendars) (icon: .chevron_right, label: "Next week", group: "Window") {
    c.anchor_at = c.anchor_at + 1w
}

/// The window shows the month before.
action previous_month(c: Calendars) uses time (
    icon: .chevron_left,
    label: "Previous month",
    group: "Window",
) {
    let first = first_of_month(c.anchor_at.day())
    c.anchor_at = midnight(first_of_month(first - 1d), now)
}

/// The window shows the month after.
action next_month(c: Calendars) uses time (
    icon: .chevron_right,
    label: "Next month",
    group: "Window",
) {
    let next = first_of_month(first_of_month(c.anchor_at.day()) + 32d)
    c.anchor_at = midnight(next, now)
}

/// How an event repeats: every day, week, month or year, or on chosen days of the week.
enum Repeat {
    none
    /// Every day
    daily
    /// Every week
    weekly
    /// Every month
    monthly
    /// Every year
    yearly
    /// The days chosen of every week
    weekdays
}

/// A palette place as a calendar server writes it: its name.
fn color_name(c: Color) -> Text {
    if c == .indigo {
        "indigo"
    } else if c == .emerald {
        "emerald"
    } else if c == .amber {
        "amber"
    } else if c == .red {
        "red"
    } else if c == .blue { "blue" } else if c == .violet { "violet" } else { "slate" }
}

/// The colour an event is drawn in: the one it names, or its calendar's when it names none.
fn event_colour(e: Event) -> Text {
    if e.color != "" { e.color } else if let k = e.calendar { k.color } else { "" }
}

/// Whether an event may be changed: its calendar's server keeps some for reading only.
fn writable(e: Event) -> Bool {
    if let k = e.calendar { k.writable } else { true }
}

/// Whether the guest is the person the event's account signs in as: only their own invitation
/// is answered at the server, since anyone else's answer is the organiser's record of theirs.
fn own_guest(e: Event, g: Attendee) -> Bool {
    if let k = e.calendar {
        if k.account != "" {
            if let a = calendar.accounts.find(a -> a.key == k.account) {
                return a.address != "" and a.address.lower() == g.email.lower()
            }
        }
    }
    false
}

/// Whether `by` may change or take out an entry. A change reaches the entry's server, so an agent
/// asks its person first; and what the person entered themselves, or an invitation that reached
/// the calendar another way than through the agent, is theirs to change: an agent changes only
/// an entry it put in itself, as the entry's history says.
fn changes_for(e: Event, by: Actor) -> Bool {
    by.kind() != .agent or created(e)?.who == by
}

/// Whether `by` may file an entry under categories: filing rewrites the entry whole on its
/// server, and a server that schedules by itself writes to the people an entry its person
/// organises invites. So an agent files no entry its person invites others to.
fn files_for(e: Event, by: Actor) -> Bool {
    by.kind() != .agent or not invites_others(e)
}

/// Whether the entry's person invites others to it: it names people, and its organiser is this
/// workspace or the address its account signs in as.
fn invites_others(e: Event) -> Bool {
    if e.attendees.is_empty() {
        return false
    }
    let own = account_address(e)
    e.organizer == "" or own != "" and e.organizer.lower() == own.lower()
}

/// The address the account of an entry's calendar signs in as; empty for an entry no account
/// holds.
fn account_address(e: Event) -> Text {
    if let k = e.calendar {
        if let a = calendar.accounts.find(a -> a.key == k.account) {
            return a.address
        }
    }
    ""
}

/// The value of the invitation line `name` in an invitation's text: `UID`, `METHOD`, the address
/// `ORGANIZER` names. Empty where the text holds none.
fn invitation_line(text: Text, name: Text) -> Text {
    let lines = text.split("\n").map(x -> x.trim())
    let value = field(lines, name)
    if name == "ORGANIZER" { ics_mailto(value) } else { value }
}

/// The entry an invitation's text is a version of: the one under its `UID`, if the calendar holds
/// one.
fn invitation_held(c: Calendars, text: Text) -> Option<Event> {
    let uid = invitation_line(text, "UID")
    if uid == "" { .none } else { c.events.find(e -> e.key == uid) }
}

/// Whether `by` may take in the invitation `text`: a new one, or a version of an entry it may
/// change ([`changes_for`]).
fn invitation_changes_for(c: Calendars, text: Text, by: Actor) -> Bool {
    if let e = invitation_held(c, text) { changes_for(e, by) } else { true }
}

/// Whether the invitation `text` comes from the sender of the entry it is a version of, where an
/// agent hands it over: a person's own word changes what is theirs whoever it names.
fn invitation_from_sender(c: Calendars, text: Text, by: Actor) -> Bool {
    if by.kind() != .agent {
        return true
    }
    if let e = invitation_held(c, text) {
        invitation_line(text, "ORGANIZER").lower() == e.organizer.lower()
    } else { true }
}

/// Who an invitation's text invites: each address it names as a guest, in its order. What its
/// person reads before an agent takes it in.
fn invites(text: Text) -> List<Text> {
    text
        .split("\n")
        .map(x -> x.trim())
        .filter(x -> x.starts_with("ATTENDEE"))
        .map(x -> ics_mailto(x))
        .filter(x -> x != "")
}

/// Who organises the invitation `text`: the address its `ORGANIZER` names, empty where it names
/// none.
fn organised_by(text: Text) -> Text {
    invitation_line(text, "ORGANIZER")
}

/// How many addresses an invitation's text names: its organiser's and each guest's. Every one of
/// them is shown to the person before an agent takes it in, so a text naming more than one
/// question shows is not put to them at all.
fn addresses_named(text: Text) -> Int {
    let organiser = if organised_by(text) == "" { 0 } else { 1 }
    organiser + invites(text).len()
}

/// The addresses an event invites, in its order.
fn guests(e: Event) -> List<Text> {
    e.attendees.map(g -> g.email)
}

/// The palette place a colour's name stands for, as a calendar server writes the name.
fn color_of(name: Text) -> Color {
    if name == "emerald" {
        .emerald
    } else if name == "amber" {
        .amber
    } else if name == "red" {
        .red
    } else if name == "blue" {
        .blue
    } else if name == "violet" { .violet } else if name == "slate" { .slate } else { .indigo }
}

/// A palette place in the person's words.
fn color_label(name: Text) -> Text {
    if name == "emerald" {
        std.say("Emerald")
    } else if name == "amber" {
        std.say("Amber")
    } else if name == "red" {
        std.say("Red")
    } else if name == "blue" {
        std.say("Blue")
    } else if name == "violet" {
        std.say("Violet")
    } else if name == "slate" { std.say("Slate") } else { std.say("Indigo") }
}

/// The zone an event's wall times are read in: `floating`, `UTC` or an IANA name.
fn zone_of(e: Event) -> Text {
    e.timezone
}

/// What the zone is called where a person picks it: the local time it keeps, or the zone's own
/// name.
fn zone_label(e: Event) -> Text {
    let zone = zone_of(e)
    if zone == "" or zone == "floating" { std.say("Local time") } else { zone }
}

/// The moment an event starts: its wall time where the zone it names says, or where the reader
/// is for a floating one.
fn starts(e: Event) -> Time {
    Time.from_wall(zone_of(e), e.start) ?? Time("1970-01-01T00:00:00Z")
}

/// The moment an event ends, the same way.
fn ends(e: Event) -> Time {
    Time.from_wall(zone_of(e), e.end) ?? Time("1970-01-01T00:00:00Z")
}

/// A wall time moved to be on `day`, keeping its time of day. The wall is the event zone's own
/// clock, so it moves as a date and a clock: read through a moment, its day would be the
/// reader's, and an all-day event at midnight in Berlin would stand a day early in London.
fn wall_moved(wall: Text, day: Date) -> Text {
    if wall.len() > 10 and wall.slice(10, 11) == "T" {
        "{day.iso()}{wall.slice(10, wall.len())}"
    } else { wall }
}

/// The midnight of a day where the person is, as the action reading the clock resolves it: the
/// moment the window stands on for that day.
fn midnight(d: Date, now: Time) -> Time {
    Time.parse("{d.iso()}T00:00:00", near: now) ?? now
}

/// The last day an event is on: its end's day, or for a whole-day event the midnight before.
fn end_day_of(all_day: Bool, last: Date) -> Date {
    if all_day { last - 1d } else { last }
}

/// Use the next quarter's clock on the date shown, even across a change of offset.
fn quarter_on(anchor: Time, now: Time) -> Time {
    let next = next_quarter(now)
    // Keep today's actual instant through offset changes. If rounding would
    // leave today, use this minute rather than midnight almost a day ago.
    if anchor.day() == now.day() {
        if next.day() == now.day() {
            return next
        }
        return now - Duration(now.time_of_day().seconds() % 60)
    }
    let wall = next.wall("floating") ?? ""
    // A skipped clock may advance into another date. The anchor itself is
    // already a valid instant on the selected day.
    let at = Time.from_wall("floating", wall_moved(wall, anchor.day())) ?? anchor
    if at.day() == anchor.day() { at } else { anchor }
}

/// The next quarter hour after `at`, on the clock: what New event starts one at.
fn next_quarter(at: Time) -> Time {
    let rest = at.time_of_day().seconds() % 900
    at + Duration(if rest == 0 { 0 } else { 900 - rest })
}

/// The rule an event's repeat is, in iCalendar's words: what the shared expander reads.
/// The frequency an event repeats at, as a calendar writes it; empty for one that does not.
fn frequency_of(e: Event) -> Text {
    let base = if e.repeat == .daily {
        "FREQ=DAILY"
    } else if e.repeat == .weekly or e.repeat == .weekdays {
        "FREQ=WEEKLY"
    } else if e.repeat == .monthly {
        "FREQ=MONTHLY"
    } else if e.repeat == .yearly { "FREQ=YEARLY" } else { "" }
    // The days a weekly repeat comes on are its rule's `BYDAY`, so the server keeps them.
    let days = weekday_rule(e)
    if base == "FREQ=WEEKLY" and days != "" { "{base};BYDAY={days}" } else { base }
}

/// The days a weekly repeat comes on, as its rule writes them (`MO,WE`): empty when it keeps
/// the day it stands on.
fn weekday_rule(e: Event) -> Text {
    if e.repeat != .weekly and e.repeat != .weekdays {
        return ""
    }
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .filter(day -> e.recurrence_weekdays.contains(day))
        .join(",")
}

/// One part of an iCalendar rule, by its name (`INTERVAL`), or empty where it names none.
fn rule_part(rule: Text, name: Text) -> Text {
    let part = rule.split(";").find(p -> p.starts_with("{name}=")) ?? ""
    if part == "" {
        ""
    } else {
        part.slice(name.len() + 1, part.len()).trim()
    }
}

/// The frequency of an iCalendar rule, as an event keeps it: `FREQ=WEEKLY`.
fn frequency_in(rule: Text) -> Text {
    let value = rule_part(rule, "FREQ").upper()
    if value == "" { "" } else { "FREQ={value}" }
}

/// How an event repeats, read from its rule's frequency.
fn repeat_in(rule: Text) -> Repeat {
    let value = rule_part(rule, "FREQ").upper()
    if value == "DAILY" {
        .daily
    } else if value == "WEEKLY" {
        if rule_part(rule, "BYDAY") == "" { .weekly } else { .weekdays }
    } else if value == "MONTHLY" { .monthly } else if value == "YEARLY" { .yearly } else { .none }
}

/// The whole rule an event's repeat is, in iCalendar's words: what the shared expander reads
/// and what a calendar file carries.
fn rule_of(e: Event) -> Text {
    let freq = e.recurrence
    if freq == "" {
        ""
    } else {
        let parts: List<Text> = [
            freq,
            if e.recurrence_every > 1 { "INTERVAL={e.recurrence_every}" } else { "" },
            if let u = e.recurrence_until { "UNTIL={stamp_day(u)}" } else { "" },
            if let n = e.recurrence_count { "COUNT={n}" } else { "" },
            if e.recurrence_weekdays.is_empty() or freq.contains("BYDAY=") {
                ""
            } else {
                "BYDAY={e.recurrence_weekdays.sort_by(d -> d).join(",")}"
            },
        ]
        parts.filter(x -> x != "").join(";")
    }
}

/// The first day of the month `d` is in.
fn first_of_month(d: Date) -> Date {
    d - Duration((d.day() - 1) * 86400)
}

/// The events running through any day from `first` to `last`, both included, in the calendar
/// chosen when one is.
fn between(
    c: Calendars,
    k: Option<Calendar>,
    first: Date,
    last: Date,
    hidden: Text,
) -> List<Event> {
    let within: List<Event> = if let chosen = k {
        c.events.matching(Event.calendar(chosen)).map(e -> e)
    } else { c.events.filter(e -> true) }
    within.filter(e -> e.day <= last and e.end_day >= first and not e.cancelled and kept(e, hidden))
}

/// Whether an event answers the window's search.
fn named(e: Event, q: Text) -> Bool {
    q.is_empty() or e.title.lower().contains(q.lower()) or e.location.lower().contains(q.lower())
}

/// When a repeating event comes between two days, both included, as the shared expander reads
/// its rule: a date that stands apart is an event of its own filed under the series, so the
/// series leaves that date to it.
fn meets(e: Event, from: Date, to: Date) -> List<Time> {
    if e.recurrence == "" {
        []
    } else {
        std
            .occurrences(rule_of(e), e.start, read_in(e), e.exdates, from, to)
            .map(at -> placed(e, at))
            .filter(at -> apart(e, at) == .none)
    }
}

/// What a day holds of a repeating event: its occurrence on that day, unless that day is the
/// series' own first, which its own event stands for.
fn meets_on(e: Event, d: Date) -> List<Time> {
    meets(e, d, d).filter(at -> at != starts(e))
}

/// A time the workspace's calendars hold taken: when it starts and ends, and whether it takes the
/// whole day. What a reader of free and busy times learns of an entry, and nothing else of it.
type Busy (noun: "busy time") {
    start: Time
    end: Time
    all_day: Bool = false
}

/// When the workspace's calendars are taken between two days, both included: every occurrence of
/// each entry that is not called off, as the calendar shows it, in the order they start. What a
/// member, or their agent, reads to find a time that suits; somebody who is no member of the
/// workspace reads nothing.
action busy(c: Calendars, from: Date, to: Date) -> List<Busy> (
    icon: .calendar,
    label: "Busy times",
) {
    let taken: List<Busy> = []
    let held = c.events.filter(
        e -> not e.cancelled and (e.recurrence != "" or e.day <= to and e.end_day >= from),
    )
    for e in held {
        for at in moments(e, from, to) {
            taken = taken + [Busy(start: at, end: at + (ends(e) - starts(e)), all_day: e.all_day)]
        }
    }
    taken.sort_by(b -> b.start)
}

/// An event at one of its moments: the time it is shown at and the day that time is on in the
/// event's own zone, in order with every other.
type Moment {
    event: Event
    at: Time
    day: Date
}

/// The zone the shared expander reads an event's rule in: the event's own, and UTC for a wall
/// time written nowhere in particular, which the expander places there and this app places where
/// the reader is.
fn read_in(e: Event) -> Text {
    if zone_of(e) == "floating" { "UTC" } else { zone_of(e) }
}

/// An occurrence's moment where the reader is: a wall time written nowhere in particular is
/// placed in their zone, as the event itself is.
fn placed(e: Event, at: Time) -> Time {
    if zone_of(e) == "floating" {
        if let wall = at.wall("UTC") { Time.from_wall("floating", wall) ?? at } else { at }
    } else { at }
}

/// The day a moment stands on in an event's calendar: the day people in its zone read, or the
/// person's own for a time that keeps its wall clock everywhere.
fn day_of(e: Event, at: Time) -> Date {
    at.day_in(zone_of(e))
}

/// The moments an event is shown at between two days, both included: its own start for an event
/// that does not repeat, and the occurrences of one that does.
fn moments(e: Event, from: Date, to: Date) -> List<Time> {
    if e.recurrence == "" { [starts(e)] } else { meets(e, from, to) }
}

/// Whether two events take any of the same time: an event that repeats stands on every date it
/// meets between the other's days.
fn clashes_with(o: Event, e: Event) -> Bool {
    if o.all_day or e.all_day {
        false
    } else if o.recurrence == "" {
        starts(o) < ends(e) and ends(o) > starts(e)
    } else {
        meets(o, e.day, e.end_day)
            .any(at -> at < ends(e) and at + (ends(o) - starts(o)) > starts(e))
    }
}

/// The other events in the same calendar that take any of an event's time, by their titles.
fn clashing(c: Calendars, e: Event) -> List<Text> {
    c.events
        .filter(
            o -> o != e and o.calendar == e.calendar and not o.cancelled and clashes_with(o, e),
        )
        .map(o -> o.title)
}

/// Whether a moment shown answers what the window's search holds.
fn found(r: Moment, q: Text) -> Bool {
    q.is_empty()
        or r.event.title.lower().contains(q.lower())
        or r.event.location.lower().contains(q.lower())
}

/// The days from `from` to `to`, both included: the bands the agenda stands its rows under.
fn days_between(from: Date, to: Date) -> List<Date> {
    if from > to { [] } else { [from] + days_between(from + 1d, to) }
}

/// Whether a task is due on a day from `from` to `to`, both included.
fn task_in(t: Task, from: Date, to: Date) -> Bool {
    if let day = t.due { day >= from and day <= to } else { false }
}

/// Whether a task is found by what the window's search holds.
fn task_named(t: Task, q: Text) -> Bool {
    q.is_empty() or t.title.lower().contains(q.lower())
}

/// How many of a project's tasks are open, not counting the steps under them: the count its
/// place in the sidebar shows.
fn open_in(c: Calendars, p: Project) -> Int {
    c.tasks.matching(Task.project(p)).count(t -> not t.done and t.parent == .none)
}

/// How many of a task's steps are done, of how many, on the row of the task they are steps of:
/// "1/3", and nothing for a task with no steps.
fn steps_progress(c: Calendars, t: Task) -> Option<Text> {
    let steps = c.tasks.filter(x -> x.parent == .some(t))
    if steps.is_empty() {
        .none
    } else {
        "{steps.count(x -> x.done)}/{steps.len()}"
    }
}

/// A task's priority in the person's words.
fn priority_name(p: Priority) -> Text {
    if p == .high {
        std.say("High")
    } else if p == .medium { std.say("Medium") } else if p == .low { std.say("Low") } else { "" }
}

/// A day of the week a repeat names, in the person's words: `MO` is Monday.
fn weekday_name(day: Text, short: Bool) -> Text {
    if day == "MO" {
        if short { std.say("Mon") } else { std.say("Monday") }
    } else if day == "TU" {
        if short { std.say("Tue") } else { std.say("Tuesday") }
    } else if day == "WE" {
        if short { std.say("Wed") } else { std.say("Wednesday") }
    } else if day == "TH" {
        if short { std.say("Thu") } else { std.say("Thursday") }
    } else if day == "FR" {
        if short { std.say("Fri") } else { std.say("Friday") }
    } else if day == "SA" {
        if short { std.say("Sat") } else { std.say("Saturday") }
    } else {
        if short { std.say("Sun") } else { std.say("Sunday") }
    }
}

/// The events that repeat, in the calendar chosen when one is.
fn repeating_in(c: Calendars, k: Option<Calendar>, hidden: Text) -> List<Event> {
    if let chosen = k {
        c.events.matching(Event.repeating, Event.calendar(chosen)).filter(e -> kept(e, hidden))
    } else {
        c.events.matching(Event.repeating).filter(e -> kept(e, hidden))
    }
}

/// The calendars a window record keeps out of it, as a list of their ids.
fn hidden_list(hidden: Text) -> List<Text> {
    hidden.split(",").filter(id -> id != "")
}

/// Whether an event is in a calendar the window shows: an event of the workspace's own always is.
fn kept(e: Event, hidden: Text) -> Bool {
    if let k = e.calendar { not hidden_list(hidden).contains(k.id()) } else { true }
}

/// The calendars the window keeps out, with one more kept out.
fn kept_out(hidden: Text, id: Text) -> Text {
    let kept = hidden_list(hidden).filter(x -> x != id).join(",")
    if kept == "" { id } else { "{kept},{id}" }
}

/// The calendars the window keeps out, with one shown again.
fn shown_again(hidden: Text, id: Text) -> Text {
    hidden_list(hidden).filter(x -> x != id).join(",")
}

/// What a task list is called, in the window's title and its empty state.
fn task_list_name(smart: Text) -> Text {
    if smart == "inbox" {
        std.say("Inbox")
    } else if smart == "upcoming" {
        std.say("Upcoming")
    } else if smart == "done" { std.say("Done") } else { std.say("Today") }
}

/// An event's invitation as a calendar server writes one: the event, who it is for, and no line
/// that would have a server write to anyone.
fn invitation(e: Event, g: Attendee) -> Text {
    folded(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Tilo//Calendar//EN\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:{if e.key == "" { e.id() } else { e.key }}\r\nDTSTAMP:{stamp(starts(e))}\r\nDTSTART:{stamp(starts(e))}\r\nDTEND:{stamp(ends(e))}\r\nSUMMARY:{ics_escaped(e.title)}\r\nLOCATION:{ics_escaped(e.location)}\r\nATTENDEE;CN={ics_escaped(g.name)};PARTSTAT=NEEDS-ACTION;RSVP=TRUE;SCHEDULE-AGENT=CLIENT:mailto:{g.email}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    )
}

/// What an event says, as a calendar writes it: the person's own words, else the server's.
fn describe(e: Event) -> Text {
    if e.body.text.trim() != "" { e.body.text } else { e.notes }
}

/// One event as a calendar server writes it, its lines joined.
fn ics_event(e: Event) -> Text {
    let times: List<Text> = if e.all_day {
        ["DTSTART;VALUE=DATE:{stamp_day(e.day)}", "DTEND;VALUE=DATE:{stamp_day(e.end_day + 1d)}"]
    } else {
        [time_line("DTSTART", e.start, zone_of(e)), time_line("DTEND", e.end, zone_of(e))]
    }
    let skipped: List<Text> = if e.exdates.is_empty() {
        []
    } else {
        [e.exdates.sort_by(d -> d).map(d -> "EXDATE;VALUE=DATE:{d.replace("-", "")}").join("\r\n")]
    }
    let alarm: List<Text> = if e.remind_min >= 0 {
        [
            [
                "BEGIN:VALARM",
                "ACTION:DISPLAY",
                "DESCRIPTION:{ics_escaped(e.title)}",
                "TRIGGER:-PT{e.remind_min}M",
                "END:VALARM",
            ]
                .join("\r\n"),
        ]
    } else { [] }
    let groups: List<Text> = [
        [
            "BEGIN:VEVENT",
            "UID:{if e.key == "" { e.id() } else { e.key }}",
            "X-TILO-ID:{e.id()}",
            "DTSTAMP:{stamp(starts(e))}",
            "SUMMARY:{ics_escaped(e.title)}",
            "LOCATION:{ics_escaped(e.location)}",
            "DESCRIPTION:{ics_escaped(describe(e))}",
            if e.color == "" { "" } else { "X-TILO-COLOR:{e.color}" },
            if e.organizer == "" { "" } else { "ORGANIZER:mailto:{e.organizer}" },
        ]
            .filter(x -> x != "")
            .join("\r\n"),
        times.join("\r\n"),
        if e.recurrence == "" { "" } else { "RRULE:{rule_of(e)}" },
        skipped.join("\r\n"),
        e.attendees
            .map(
                g -> "ATTENDEE;CN={ics_escaped(g.name)};ROLE={g.role};PARTSTAT={status_ical(g.status)};RSVP=TRUE;SCHEDULE-AGENT=CLIENT:mailto:{g.email}",
            )
            .join("\r\n"),
        e.categories.map(c -> "CATEGORIES:{ics_escaped(c)}").join("\r\n"),
        alarm.join("\r\n"),
        "END:VEVENT",
    ]
    groups.filter(g -> g != "").join("\r\n")
}

/// One task as a calendar server writes it, its lines joined.
fn ics_task(t: Task) -> Text {
    let groups: List<Text> = [
        [
            "BEGIN:VTODO",
            "UID:{t.id()}",
            "SUMMARY:{ics_escaped(t.title)}",
            "DESCRIPTION:{ics_escaped(t.notes.text)}",
            "PRIORITY:{priority_ical(t.priority)}",
            "STATUS:{task_status(t.done)}",
        ]
            .join("\r\n"),
        if let due = t.due { "DUE;VALUE=DATE:{stamp_day(due)}" } else { "" },
        "END:VTODO",
    ]
    groups.filter(g -> g != "").join("\r\n")
}

/// The calendar (every event and task it holds, or only one event) as an iCalendar file, for
/// a person to save or an agent to hand on. Nothing is written by this. The system's one
/// Export… lists it, and saves the file where the person says.
action export_calendar(c: Calendars, e: Option<Event> = .none) -> File (
    icon: .download,
    label: "Export calendar",
    export: "iCalendar",
) {
    let events = if let one = e { [one] } else { c.events.map(x -> x) }
    let tasks: List<Task> = if e == .none { c.tasks.map(x -> x) } else { [] }
    let text = [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//Tilo//Calendar//EN",
        events.map(x -> ics_event(x)).join("\r\n"),
        tasks.map(x -> ics_task(x)).join("\r\n"),
        "END:VCALENDAR",
    ]
        .filter(x -> x != "")
        .join("\r\n")
    File.of_text("calendar.ics", folded(text))
}

/// Takes an invitation into the calendar: the event it asks for is kept by the account's server
/// where one can be written to it, so the organiser hears the answer, and by this workspace
/// otherwise. What the server took comes back with the account's next sync.
action take_invitation(c: Calendars, text: Text) -> Text uses time (
    icon: .calendar,
    label: "Take an invitation in",
    shows: [
    addresses_named(text),
    (organised_by(text), .addresses),
    (invites(text), .addresses),
    (text, .long),
],
) {
    require text.find("BEGIN:VEVENT") != .none "That is not a calendar invitation"
    // An agent brings up to date and takes out only an invitation it put in itself, and only
    // for the sender it came from: the text it hands over is its own writing, and naming the
    // entry's organiser proves nothing.
    require invitation_changes_for(c, text, invoker) "That entry is its person's: an agent changes only what it put in itself"
    require invitation_from_sender(c, text, invoker) "Only its sender changes or calls off an invitation, and this one names another"
    let uid = invitation_line(text, "UID")
    let held = invitation_held(c, text)
    if let k = c.calendars.find(k -> k.account != "" and k.writable) {
        // What is put in for the first time is the invoker's entry from now on, as its history
        // says: it stands here under its UID until its server's copy of it comes in over it.
        if held == .none and uid != "" and invitation_line(text, "METHOD") != "CANCEL" {
            let start = wall_text(invitation_line(text, "DTSTART"))
            c.events.insert(
                Event(
                    key: uid,
                    title: invitation_line(text, "SUMMARY"),
                    start: start,
                    end: start,
                    organizer: invitation_line(text, "ORGANIZER"),
                    day: Date.parse(start, near: now) ?? today,
                    end_day: Date.parse(start, near: now) ?? today,
                ),
            )
        }
        outside("caldav.import", (k.account, k.key, text))
        std.say("Added to {k.name}")
    } else {
        import_ics(c, File.of_text("invitation.ics", text))
    }
}

/// Imports the events and tasks of an iCalendar file, and answers how many it took: what a
/// person's own file offers, and what another calendar exported, such as the calendars another
/// computer's mail program kept. An event the calendar holds already, by its `UID`, is kept
/// once, so importing the same file again adds nothing. A line naming a zone this build cannot
/// read is read in the person's zone.
action import_ics(c: Calendars, file: File) -> Text uses time (
    icon: .upload,
    label: "Import calendar",
    opens: ["text/calendar", .ics, .ical],
) {
    let read = match file.text() {
        .ok(text) => unfolded(text),
        .err(why) => {
            return std.say("Could not read {file.name}: {why}")
        }
    }
    // A calendar's parts, each a block between its BEGIN and END: what one event or task says,
    // read by its own lines. An event's own blocks (an alarm) end without each being one.
    let events = read
        .split("END:VEVENT")
        .filter(x -> x.contains("BEGIN:VEVENT") and not ics_held(c, x))
    for segment in events {
        let chunk = segment.split("BEGIN:VEVENT").last() ?? ""
        let lines = chunk.split("\n")
        let title = ics_text(field(lines, "SUMMARY"))
        let all_day = chunk.find("DTSTART;VALUE=DATE") != .none
        let zone = import_zone(lines, "DTSTART")
        let start_wall = wall_text(field(lines, "DTSTART"))
        if start_wall != "" {
            let end_wall = if field(lines, "DTEND") == "" {
                start_wall
            } else { wall_text(field(lines, "DTEND")) }
            let rule = field(lines, "RRULE")
            let every = rule_part(rule, "INTERVAL")
            let count = rule_part(rule, "COUNT")
            let until = rule_part(rule, "UNTIL")
            let made = c.events.insert(
                Event(
                    key: field(lines, "UID"),
                    title: title,
                    start: start_wall,
                    end: end_wall,
                    all_day: all_day,
                    timezone: zone,
                    location: ics_text(field(lines, "LOCATION")),
                    body: RichText(ics_text(field(lines, "DESCRIPTION"))),
                    recurrence: frequency_in(rule),
                    repeat: repeat_in(rule),
                    recurrence_every: if every == "" { 1 } else { every.to_int() ?? 1 },
                    recurrence_until: if until == "" {
                        .none
                    } else { Date.parse(wall_text(until), near: now) },
                    recurrence_count: if count == "" { .none } else { count.to_int() },
                    color: field(lines, "X-TILO-COLOR"),
                    organizer: ics_mailto(field(lines, "ORGANIZER")),
                    day: Date.parse(start_wall, near: now) ?? today,
                    end_day: end_day_of(all_day, Date.parse(end_wall, near: now) ?? today),
                    calendar: c.calendars.first(),
                ),
            )
            for day in rule_part(rule, "BYDAY").split(",") {
                if day.trim() != "" {
                    made.recurrence_weekdays.add(day.trim().upper())
                }
            }
            for line in lines.filter(x -> x.starts_with("EXDATE")) {
                for part in (line.split(":").last() ?? "").split(",") {
                    if let d = Date.parse(wall_text(part), near: now) { made.exdates.add(d.iso()) }
                }
            }
            for line in lines.filter(x -> x.starts_with("ATTENDEE")) {
                if let g = ics_guest(line) { made.attendees.insert(g) }
            }
            if let told = ics_remind(field(lines, "TRIGGER")) {
                made.remind_min = told
                made.remind = reminder_at(made, told, now) ?? Time("1970-01-01T00:00:00Z")
            }
        }
    }
    let tasks = read.split("END:VTODO").filter(x -> x.contains("BEGIN:VTODO"))
    for segment in tasks {
        let chunk = segment.split("BEGIN:VTODO").last() ?? ""
        let lines = chunk.split("\n")
        let task = c.tasks.insert(
            Task(
                title: ics_text(field(lines, "SUMMARY")),
                done: field(lines, "STATUS") == "COMPLETED",
                due: Date.parse(wall_text(field(lines, "DUE")), near: now),
                notes: RichText(ics_text(field(lines, "DESCRIPTION"))),
            ),
        )
        task.priority = priority_of(field(lines, "PRIORITY"))
    }
    std.say("Imported {events.len()} events and {tasks.len()} tasks")
}

/// The zone a time line names: its `TZID`, `UTC` for a `Z`, floating where it names neither.
fn import_zone(lines: List<Text>, name: Text) -> Text {
    let named = ics_zone(lines, name)
    if named != "" {
        named
    } else if field(lines, name).trim().ends_with("Z") { "UTC" } else { "floating" }
}

/// The zone a line names in its `TZID` property (`TZID=Europe/Berlin`), or empty where it
/// names none. Thunderbird writes the zone's name behind a prefix of its own
/// (`/mozilla.org/20050126_1/America/New_York`), which is left out.
fn ics_zone(lines: List<Text>, name: Text) -> Text {
    let line = lines.find(x -> x.starts_with("{name};") and x.contains("TZID=")) ?? ""
    if let at = line.find("TZID=") {
        let rest = line.slice(at + 5, line.len())
        let zone = if let colon = rest.find(":") {
            rest.slice(0, colon).trim()
        } else { rest.trim() }
        if zone.starts_with("/mozilla.org/") {
            let tail = zone.slice(13, zone.len())
            if let slash = tail.find("/") { tail.slice(slash + 1, tail.len()) } else { zone }
        } else { zone }
    } else { "" }
}

/// Whether the calendar holds the event a file's block describes already: one with its `UID`.
/// A file this calendar exported names the entry's resource id as its `UID` where no server
/// gave it one, so the file it wrote reads back as the entries it came from.
fn ics_held(c: Calendars, block: Text) -> Bool {
    let uid = field(block.split("\n"), "UID")
    uid != ""
        and (c.events.find(e -> e.key == uid) != .none or c.events.find(e -> e.id() == uid) != .none)
}

/// A calendar file's text with each long line whole again: a line it folded goes on in the
/// next one, which starts with a space or a tab.
fn unfolded(text: Text) -> Text {
    text.replace("\r\n ", "").replace("\r\n\t", "").replace("\n ", "").replace("\n\t", "")
}

/// A calendar file's text with its long lines folded as iCalendar writes them: no line longer
/// than 75 octets, and a longer one continued on the next line after a space.
fn folded(text: Text) -> Text {
    text.split("\r\n").map(line -> fold_line(line)).join("\r\n")
}

/// One line folded at 75 octets, a continuation line holding one octet less for its leading
/// space.
fn fold_line(line: Text) -> Text {
    let out = ""
    let used = 0
    let continuation = false
    for ch in line.split("") {
        let width = Bytes.from_text(ch).len()
        let budget = if continuation { 74 } else { 75 }
        if used > 0 and used + width > budget {
            out = out + "\r\n "
            continuation = true
            used = 0
        }
        out = out + ch
        used = used + width
    }
    out
}

/// A text value as a calendar file writes it: its backslashes, commas, semicolons and line
/// breaks escaped, so a reader reads the words the person wrote.
fn ics_escaped(value: Text) -> Text {
    value
        .replace("\r", "")
        .replace("\\", "\\\\")
        .replace("\n", "\\n")
        .replace(",", "\\,")
        .replace(";", "\\;")
}

/// A text value as a calendar file escapes it (`\,`, `\;`, `\n`), as it reads.
fn ics_text(value: Text) -> Text {
    value
        .replace("\\n", "\n")
        .replace("\\N", "\n")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}

/// A wall time as a calendar line: `DTSTART:20261124T090000` for a floating one, with `Z` for
/// UTC's, and `DTSTART;TZID=Europe/Berlin:20261124T090000` for a named zone's.
fn time_line(name: Text, wall: Text, zone: Text) -> Text {
    let digits = wall.replace("-", "").replace(":", "")
    if zone == "floating" {
        "{name}:{digits}"
    } else if zone == "UTC" { "{name}:{digits}Z" } else { "{name};TZID={zone}:{digits}" }
}

/// The wall time a calendar time line holds, as its own text: `20261124T090000` is
/// `2026-11-24T09:00:00`.
fn wall_text(value: Text) -> Text {
    let trimmed = value.trim()
    let digits = if trimmed.ends_with("Z") { trimmed.slice(0, trimmed.len() - 1) } else { trimmed }
    if digits.len() >= 15 {
        "{digits.slice(0, 4)}-{digits.slice(4, 6)}-{digits.slice(6, 8)}T{digits.slice(9, 11)}:{digits.slice(11, 13)}:{digits.slice(13, 15)}"
    } else if digits.len() >= 8 {
        "{digits.slice(0, 4)}-{digits.slice(4, 6)}-{digits.slice(6, 8)}T00:00:00"
    } else { "" }
}

/// The address a line's `mailto:` names, or empty.
fn ics_mailto(value: Text) -> Text {
    if let at = value.find("mailto:") {
        value.slice(at + 7, value.len()).trim()
    } else { value.trim() }
}

/// One guest as a line names them: `ATTENDEE;CN=Ada;ROLE=required;PARTSTAT=NEEDS-ACTION:mailto:…`.
fn ics_guest(line: Text) -> Option<Attendee> {
    let email = ics_mailto(line)
    if email == "" {
        .none
    } else {
        let name = ics_parameter(line, "CN=")
        let role = ics_parameter(line, "ROLE=")
        return .some(
            Attendee(
                name: if name == "" { email } else { name },
                email: email,
                status: ics_parameter(line, "PARTSTAT=").lower(),
                role: if role == "" { "required" } else { role.lower() },
            ),
        )
    }
}

/// The value of the property `parameter` (with its `=`) on a line, empty where the line does
/// not name it.
fn ics_parameter(line: Text, parameter: Text) -> Text {
    if let at = line.find(parameter) {
        let rest = line.slice(at + parameter.len(), line.len())
        let end = if let semicolon = rest.find(";") {
            semicolon
        } else if let colon = rest.find(":") { colon } else { rest.len() }
        rest.slice(0, end).trim()
    } else { "" }
}

/// The minutes before a start a `TRIGGER` line names (`-PT30M`), or none.
fn ics_remind(value: Text) -> Option<Int> {
    let trigger = value.trim()
    if trigger.starts_with("-PT") and trigger.ends_with("M") {
        trigger.slice(3, trigger.len() - 1).to_int()
    } else { .none }
}

/// The value of a line named `name`, without the properties after its name: `SUMMARY:Standup`
/// is `Standup`, and a line the block does not hold is empty.
fn field(lines: List<Text>, name: Text) -> Text {
    let line = lines.find(x -> x.starts_with("{name}:") or x.starts_with("{name};")) ?? ""
    if let at = line.find(":") { line.slice(at + 1, line.len()).trim() } else { "" }
}

/// A task's priority as a calendar server numbers it: 1 high, 5 medium, 9 low, 0 none.
fn priority_ical(p: Priority) -> Text {
    if p == .high { "1" } else if p == .medium { "5" } else if p == .low { "9" } else { "0" }
}

/// The priority a calendar server's number names.
fn priority_of(text: Text) -> Priority {
    let value = text.trim()
    if value == "1" or value == "2" or value == "3" {
        .high
    } else if value == "4" or value == "5" or value == "6" {
        .medium
    } else if value == "7" or value == "8" or value == "9" { .low } else { .none }
}

/// A task's state as a calendar server writes it.
fn task_status(done: Bool) -> Text {
    if done { "COMPLETED" } else { "NEEDS-ACTION" }
}

/// A guest's answer as a calendar server writes it.
fn status_ical(status: Text) -> Text {
    if status == "accepted" {
        "ACCEPTED"
    } else if status == "tentative" {
        "TENTATIVE"
    } else if status == "declined" { "DECLINED" } else { "NEEDS-ACTION" }
}

/// A day as iCalendar writes it: `20261123`.
fn stamp_day(d: Date) -> Text {
    d.iso().replace("-", "")
}

/// A moment as iCalendar writes it: `20261123T090000Z`.
fn stamp(at: Time) -> Text {
    at.iso().replace("-", "").replace(":", "")
}

/// The timeline switches from event titles to activity marks below 88dp per day.
fn month_schedule(place: Text, width: Float) -> Bool {
    place == "month" and width < 7.0 * 88.0
}

/// The calendar's window: the week, the month and what is coming, in the sidebar, over the events
/// of the calendars chosen there.
view window(c: Calendars) {
    state place: Text = "month"
    state chosen: Option<Calendar> = .none
    state searched: Text = ""
    // The task list the window shows, and the project it is narrowed to when one is chosen.
    state smart: Text = "today"
    state task_project: Option<Project> = .none
    // The day the sidebar's own calendar shows ringed, which is where the window goes.
    state picked: Option<Date> = .some(c.anchor_at.day())
    // Whether the keyboard reference is open.
    state help: Bool = false
    // A window asked to show an event shows the week it stands on and opens it.
    on show(e: Event): set(place, "week").then(open(e))
    // A window asked to show a project lists its tasks.
    on show(p: Project): set(place, "tasks").then(set(task_project, .some(p)))
    // A window asked to show one calendar shows its events alone, as choosing it in the sidebar does.
    on show(k: Calendar): set(chosen, .some(k))
    // The places the launcher, the palette, an agent or a script opens the window at.
    on show week "Week" (key: "W", icon: .columns_2): set(place, "week")
    on show month "Month" (key: "M", icon: .calendar): set(place, "month")
    on show day "Day" (key: "D", icon: .calendar): set(place, "day")
    on show agenda "Agenda" (key: "A", icon: .list): set(place, "agenda")
    on show tasks "Tasks" (icon: .list_checks): set(place, "tasks")
    on show accounts "Calendar accounts" (icon: .settings): set(place, "accounts")
    on show calendars "All calendars": set(chosen, .none)
    on show inbox "Task inbox": set(place, "tasks")
        .then(set(smart, "inbox"))
        .then(set(task_project, .none))
    on show today "Today's tasks": set(place, "tasks")
        .then(set(smart, "today"))
        .then(set(task_project, .none))
    on show upcoming "Upcoming tasks": set(place, "tasks")
        .then(set(smart, "upcoming"))
        .then(set(task_project, .none))
    on show done "Done tasks": set(place, "tasks")
        .then(set(smart, "done"))
        .then(set(task_project, .none))
    let day = c.anchor_at.day()
    let hidden = hidden_ids(c)
    // The navigator covers six weeks, including days in the adjacent months.
    let grid_start = first_of_month(day).start_of_week()
    let grid_end = grid_start + 41d
    let marked_days = between(c, chosen, grid_start, grid_end, hidden)
        .filter(e -> named(e, searched))
        .map(e -> e.day.iso())
        + repeating_in(c, chosen, hidden)
            .filter(e -> not e.cancelled and named(e, searched))
            .flat_map(
                e -> meets(e, grid_start, grid_end).map(at -> day_of(e, at).iso()),
            )
    let week_start = day.start_of_week()
    let period = if place == "month" {
        let first = first_of_month(day)
        "{first} – {first_of_month(first + 32d) - 1d}"
    } else if place == "day" {
        "{day}"
    } else if place == "agenda" {
        "{day} – {day + 20d}"
    } else if place == "tasks" {
        if let p = task_project { p.name } else { task_list_name(smart) }
    } else if place == "accounts" {
        std.say("Calendar accounts")
    } else { "{week_start} – {week_start + 6d}" }
    let title = period
    // The span numbers only (`6/29–7/5`), which the window's bar stands where the month names do
    // not fit: a phone's bar keeps its title and the app's primary together.
    let title_short = if place == "week" {
        std.day_range(week_start, week_start + 6d)
    } else if place == "month" {
        std.day_range(first_of_month(day), first_of_month(first_of_month(day) + 32d) - 1d)
    } else { "" }
    ui.NavShell(
        content_kind: .page,
        title: title,
        title_short: title_short,
        sidebar_title: "Calendar",
        sidebar_collapse: .drawer,
    ) {
        on search(q: Text): set(searched, q)
        // What each account's server says of itself stands beside the sidebar's name, so a
        // calendar whose server will not answer is seen from wherever the person is.
        sidebar_actions: {
            for a in c.accounts {
                std.service_mark(account_name(a), a.online, a.trouble)
            }
        }
        actions: {
            if place == "month" or place == "day" {
                dated_event_button(c)
            } else {
                ui.Button(
                    "New event",
                    icon: .calendar_plus,
                    icon_only: space.compact,
                    key: "N",
                    role: .primary,
                ) {
                    on press: new_event(c)
                }
            }
            ui.Button(
                "",
                icon: .circle_help,
                icon_only: true,
                accessible_name: std.say("Keyboard shortcuts"),
                keys: ["?"],
            ) {
                on press: set(help, true)
            }
            if place == "agenda" {
                ui.Button(
                    "",
                    icon: .chevron_left,
                    icon_only: true,
                    accessible_name: std.say("Previous week"),
                    keys: ["ArrowLeft", "["],
                ) {
                    on press: previous_week(c)
                }
                ui.Button(std.say("Today"), icon: .calendar) {
                    on press: show_today(c)
                }
                ui.Button(
                    "",
                    icon: .chevron_right,
                    icon_only: true,
                    accessible_name: std.say("Next week"),
                    keys: ["ArrowRight", "]"],
                ) {
                    on press: next_week(c)
                }
            }
            // One way into an event in the bar: the primary New event, with the line under it.
            // Quick add stands in the menu, where a menu lists everything, and on its key.
            ui.Button(
                "",
                icon: .refresh,
                icon_only: true,
                accessible_name: std.say("Sync calendars"),
            ) {
                on press: sync(c)
            }
        }
        sidebar: {
            stack(fill: true, gap: .none) {
                ui.Scroll(fill: 1.0, fill_height: true) {
                    stack(gap: .related) {
                        stack(align: .center, padding: .related) {
                            ui.DatePicker(
                                bind: picked,
                                label: std.say("Mini month"),
                                navigator: true,
                                marked: marked_days,
                            ) {
                                on change(at): go_to_day(c, at)
                            }
                        }
                        ui.NavList(selected: place) {
                            ui.NavItem("day", std.say("Day"), icon: .calendar) {
                                on select: set(place, "day")
                            }
                            ui.NavItem("week", std.say("Week"), icon: .columns_2) {
                                on select: set(place, "week")
                            }
                            ui.NavItem("month", std.say("Month"), icon: .calendar) {
                                on select: set(place, "month")
                            }
                            ui.NavItem("agenda", std.say("Agenda"), icon: .list) {
                                on select: set(place, "agenda")
                            }
                            ui.NavItem("tasks", std.say("Tasks"), icon: .list_checks) {
                                on select: set(place, "tasks")
                            }
                            if place == "tasks" {
                                ui.NavSection(std.say("Calendar tasks")) {
                                    ui.NavItem(
                                        "inbox",
                                        std.say("Inbox"),
                                        icon: .inbox,
                                        count: c.tasks.matching(Task.inbox).len(),
                                    ) {
                                        on select: set(smart, "inbox")
                                            .then(
                                                set(task_project, .none),
                                            )
                                    }
                                    ui.NavItem(
                                        "today",
                                        std.say("Today"),
                                        icon: .star,
                                        count: c.tasks.matching(Task.today).len(),
                                    ) {
                                        on select: set(smart, "today")
                                            .then(
                                                set(task_project, .none),
                                            )
                                    }
                                    ui.NavItem(
                                        "upcoming",
                                        std.say("Upcoming"),
                                        icon: .calendar,
                                        count: c.tasks.matching(Task.upcoming).len(),
                                    ) {
                                        on select: set(smart, "upcoming")
                                            .then(
                                                set(task_project, .none),
                                            )
                                    }
                                    ui.NavItem("done", std.say("Done"), icon: .circle_check) {
                                        on select: set(smart, "done").then(set(task_project, .none))
                                    }
                                }
                                ui.NavSection(std.say("Projects"), add: new_project(c)) {
                                    for p in c.projects.sort_by(x -> x.order) {
                                        ui.NavItem(
                                            p.id(),
                                            p.name,
                                            icon: .folder,
                                            item: p,
                                            count: open_in(c, p),
                                        ) {
                                            on select: set(task_project, .some(p))
                                        }
                                    }
                                }
                            }
                            // The calendars: the workspace's own under their own heading, each account's
                            // under the account it comes from, so a window of several accounts says which
                            // calendar is whose. A calendar kept out of the window says so under its name,
                            // and its menu shows it again.
                            ui.NavSection(std.say("Calendars"), add: new_calendar(c)) {
                                ui.NavItem("all", std.say("All calendars"), icon: .calendar) {
                                    on select: set(chosen, .none)
                                }
                                for k in c.calendars.filter(k -> k.account == "") {
                                    calendar_place(c, k, chosen, hidden)
                                }
                            }
                            for a in c.accounts {
                                // The account's heading wears the colour of the first calendar it holds, so
                                // a window of several accounts says which colour is whose. A toolkit prop's
                                // enum has no name in the language, so the chain is written here too.
                                let first_color = c.calendars.find(k -> k.account == a.key)?.color
                                    ?? ""
                                ui.NavSection(
                                    account_name(a),
                                    summary: account_summary(a),
                                    item: a,
                                    collapsible: true,
                                    tone: if first_color == "emerald" {
                                        .third
                                    } else if first_color == "amber" {
                                        .second
                                    } else if first_color == "red" {
                                        .sixth
                                    } else if first_color == "blue" {
                                        .seventh
                                    } else if first_color == "violet" {
                                        .fourth
                                    } else if first_color == "slate" {
                                        .neutral
                                    } else if first_color == "indigo" {
                                        .first
                                    } else { .neutral },
                                ) {
                                    for k in c.calendars.filter(k -> k.account == a.key) {
                                        calendar_place(c, k, chosen, hidden)
                                    }
                                }
                            }
                            if hidden != "" {
                                ui.NavItem("show-all", std.say("Show all calendars"), icon: .eye) {
                                    on select: show_all_calendars(c)
                                }
                            }
                        }
                    }
                }
                // Keep account settings within reach even with many calendars.
                divider()
                ui.NavList(selected: place) {
                    ui.NavItem("accounts", std.say("Calendar accounts"), icon: .settings) {
                        on select: set(place, "accounts")
                    }
                }
            }
        }
        content: {
            if place == "accounts" {
                // The accounts' own pane, scoped to the calendars they feed: the same one
                // Settings shows, standing where a person adds or repairs a calendar account.
                ui.Scroll(fill_height: true) {
                    stack(padding: .group, gap: .related, fill: true) {
                        settings.accounts_pane(kind: .some(.calendar))
                    }
                }
            } else {
                let accounts: Action = set(place, "accounts")
                if place == "tasks" {
                    stack(gap: .related, fill: true) {
                        account_notices(c, accounts)
                        tasks(c, smart, task_project, searched)
                    }
                } else {
                    schedule(
                        c,
                        chosen,
                        searched,
                        hidden,
                        place,
                        set(place, "day"),
                        set(place, "month"),
                        accounts,
                        fill: true,
                    )
                }
            }
        }
    }
    if help {
        shortcuts_sheet(help)
    }
}

/// The schedule measures the pane beside the sidebar. Pass navigation as actions
/// so this view gets its own layout boundary when the sidebar opens or resizes.
view schedule(
    c: Calendars,
    chosen: Option<Calendar>,
    searched: Text,
    hidden: Text,
    place: Text,
    show_day: Action,
    show_month: Action,
    accounts: Action,
) {
    let day = c.anchor_at.day()
    state picked: Option<Date> = .some(c.anchor_at.day())
    if month_schedule(place, space.width * space.rem) {
        // Reserve one touch target per week and give the rest to the schedule.
        let first = first_of_month(day)
        let last = first_of_month(first + 32d) - 1d
        let weeks = if first.start_of_week() + 35d <= last {
            6.0
        } else if first.start_of_week() + 28d <= last { 5.0 } else { 4.0 }
        // Keep room for the window header, a day heading and two rows.
        // If seven dates or the schedule cannot fit, use the full month
        // list so every day remains reachable without a grid.
        let grid_height = 112.0 + weeks * 48.0
        let month_list = space.width * space.rem < 352.0
            or space.height * space.rem < grid_height + 208.0
        stack(gap: .none, fill: true) {
            if month_list {
                timeline_controls(c, place, picked)
            } else {
                stack(height: grid_height * 1dp) {
                    timeline(c, chosen, searched, hidden, place, picked, show_month)
                }
            }
            agenda(c, chosen, searched, hidden, place, accounts, month_list: month_list)
        }
    } else if place == "week" and space.compact {
        // A phone's week is the days it holds, one after another: the timeline's seven
        // columns leave a chip nothing of its title, and a list of them reads. The
        // period's own line stands over it, so the week is still a week to move through.
        stack(gap: .related, fill: true) {
            period_bar(c, place, picked)
            agenda(c, chosen, searched, hidden, place, accounts)
        }
    } else if place == "agenda" {
        agenda(c, chosen, searched, hidden, place, accounts)
    } else {
        stack(gap: .related, fill: true) {
            account_notices(c, accounts)
            timeline(c, chosen, searched, hidden, place, picked, show_day)
        }
    }
}

/// One calendar in the sidebar: choosing it shows its events alone, and its menu keeps it out
/// of the window or shows it again, and asks its account's server for what it holds.
template view calendar_place(
    c: Calendars,
    k: Calendar,
    chosen: State<Option<Calendar>>,
    hidden: Text,
) {
    ui.NavItem(
        k.id(),
        k.name,
        icon: .calendar,
        item: k,
        tone: if k.color == "emerald" {
            .third
        } else if k.color == "amber" {
            .second
        } else if k.color == "red" {
            .sixth
        } else if k.color == "blue" {
            .seventh
        } else if k.color == "violet" {
            .fourth
        } else if k.color == "slate" {
            .neutral
        } else if k.color == "indigo" { .first } else { .neutral },
        secondary: if hidden_list(hidden).contains(k.id()) { std.say("Hidden") } else { "" },
    ) {
        on select: set(chosen, .some(k))
        menu: {
            if hidden_list(hidden).contains(k.id()) {
                ui.MenuItem(std.say("Show"), icon: .eye) {
                    on choose: show_calendar(c, k)
                }
            } else {
                ui.MenuItem(std.say("Hide"), icon: .eye_off) {
                    on choose: hide_calendar(c, k)
                }
            }
            if k.account != "" {
                ui.MenuItem(std.say("Sync this calendar"), icon: .refresh) {
                    on choose: sync_calendar(k)
                }
            }
            ui.MenuSeparator()
            for tone in ["indigo", "emerald", "amber", "red", "blue", "violet", "slate"] {
                ui.MenuItem(color_label(tone), icon: .palette, checked: k.color == tone) {
                    on choose: set_calendar_color(k, color_of(tone))
                }
            }
        }
    }
}

/// The keyboard reference: what a press does in the calendar window.
view shortcuts_sheet(open: State<Bool>) {
    ui.ModalDialog(
        title: "Keyboard shortcuts",
        icon: .circle_help,
        open: open,
        secondary: "Close",
    ) {
        on act_secondary: set(open, false)
        on dismiss: set(open, false)
        stack(gap: .related, padding: .related) {
            ui.KeyHints {
                ui.KeyHint(["M"], "Month view")
                ui.KeyHint(["W"], "Week view")
                ui.KeyHint(["D"], "Day view")
                ui.KeyHint(["A"], "Agenda view")
                ui.KeyHint(["T"], "Today")
                ui.KeyHint(["[", "]"], "Previous or next period")
                ui.KeyHint(["Left, Right"], "Previous or next day")
                ui.KeyHint(["Up, Down"], "Previous or next week")
                ui.KeyHint(["N"], "New event")
                ui.KeyHint(["Shift+N"], "Quick add")
                ui.KeyHint(["Delete"], "Delete the event on its page")
                ui.KeyHint(["Esc"], "Close a sheet or a menu")
                ui.KeyHint(["?"], "Show this reference")
            }
        }
    }
}

/// What each account's server says of itself, over the window: a server that cannot be reached
/// says so with "Sync again", calendars it would not take say why, and one being asked now says
/// that. An account that stands well and is not being asked takes no room. What it says leads to
/// the accounts' own place in this window, where the account is repaired.
template view account_notices(c: Calendars, accounts: Action) {
    for a in c.accounts {
        let who = account_name(a)
        if a.trouble != "" {
            stack(padding: .group, gap: .tight) {
                std.service_banner(
                    who,
                    a.online,
                    a.trouble,
                    retry: sync_account(a),
                    fetched: fetched_clock(a),
                    retry_label: std.say("Sync again"),
                )
                // What a server refuses is changed where the account is: its address, its
                // password, or the calendars it offers.
                ui.Link("calendar://accounts", label: std.say("Open account settings")) {
                    on activate: accounts
                }
            }
        } else if a.checking {
            stack(padding: .group, gap: .tight) {
                ui.Spinner(std.say("Syncing {who}…"))
            }
        }
    }
    // A calendar kept by an account the workspace no longer configures said nothing of its
    // server: its events stand as they were last read. A workspace with no account adds one in
    // the sidebar's "Calendar accounts", where accounts are kept.
    for k in c.calendars {
        if k.account != "" and not c.accounts.any(a -> a.key == k.account) {
            stack(padding: .group, gap: .tight) {
                ui.Banner(
                    std.say("{k.name} is no longer kept"),
                    message: std.say(
                        "Its account is not configured any more. Add it back in Settings, or its events stay as they are.",
                    ),
                    kind: .neutral,
                    icon: .calendar,
                )
                ui.Link("calendar://accounts", label: std.say("Open account settings")) {
                    on activate: accounts
                }
            }
        }
    }
}

/// Whether the address book holds anyone with an address to invite.
fn book_has_email(book: contacts.Book) -> Bool {
    book.contacts.any(who -> not who.emails.is_empty())
}

/// What an account is called: its name, or the address it signs in with when it has none.
fn account_name(a: Account) -> Text {
    if a.name != "" { a.name } else { a.address }
}

/// The last sync's counts stay separate from the account name so both remain readable.
fn account_summary(a: Account) -> Option<Text> {
    if a.calendars > 0 or a.events > 0 {
        .some("{calendars_word(a.calendars)}, {events_word(a.events)}")
    } else { .none }
}

/// How many calendars, in the person's words: one is a calendar, more are calendars.
fn calendars_word(n: Int) -> Text {
    if n == 1 { std.say("{n} calendar") } else { std.say("{n} calendars") }
}

/// How many entries, in the person's words: one is an event, more are events.
fn events_word(n: Int) -> Text {
    if n == 1 { std.say("{n} event") } else { std.say("{n} events") }
}

/// When an account's calendars were last taken in, as the clock the person reads: empty while
/// they never were.
fn fetched_clock(a: Account) -> Text {
    let not_told = Time("1970-01-01T00:00:00Z")
    if a.fetched <= not_told {
        return ""
    }
    a.fetched.clock()
}

/// What moves the window through its days and weeks: the arrows and Today of the place it
/// stands on, the weeks by key, and the day a person picks. A phone's line is one line, so the
/// arrows stand for the two week commands there.
template view period_bar(c: Calendars, place: Text, picked: State<Option<Date>>) {
    row(gap: .tight, align: .center, wrap: true) {
        if place == "day" {
            ui.Button(
                "",
                icon: .chevron_left,
                icon_only: true,
                accessible_name: std.say("Previous day"),
                keys: ["ArrowLeft", "["],
            ) {
                on press: previous_day(c)
            }
            ui.Button(std.say("Today"), role: .plain) {
                on press: show_today(c)
            }
            ui.Button(
                "",
                icon: .chevron_right,
                icon_only: true,
                accessible_name: std.say("Next day"),
                keys: ["ArrowRight", "]"],
            ) {
                on press: next_day(c)
            }
        } else if place == "month" {
            ui.Button(
                "",
                icon: .chevron_left,
                icon_only: true,
                accessible_name: std.say("Previous month"),
                keys: ["ArrowLeft", "["],
            ) {
                on press: previous_month(c)
            }
            ui.Button(std.say("Today"), role: .plain) {
                on press: show_today(c)
            }
            ui.Button(
                "",
                icon: .chevron_right,
                icon_only: true,
                accessible_name: std.say("Next month"),
                keys: ["ArrowRight", "]"],
            ) {
                on press: next_month(c)
            }
        } else {
            ui.Button(
                "",
                icon: .chevron_left,
                icon_only: true,
                accessible_name: std.say("Previous week"),
                keys: ["ArrowLeft", "["],
            ) {
                on press: previous_week(c)
            }
            ui.Button(std.say("Today"), role: .plain) {
                on press: show_today(c)
            }
            ui.Button(
                "",
                icon: .chevron_right,
                icon_only: true,
                accessible_name: std.say("Next week"),
                keys: ["ArrowRight", "]"],
            ) {
                on press: next_week(c)
            }
        }
        // Weeks by the keyboard, from whichever view the window shows: Up and Down answer
        // while the menu is shut, as a control's offered commands do. A phone's week holds its
        // line with the arrows alone, which are the two commands.
        if not (space.compact and place == "week" or month_schedule(place, space.width * space.rem)) {
            ui.MenuButton(std.say("Jump"), icon: .arrow_up_down, role: .plain) {
                ui.MenuItem(std.say("Previous week"), key: "ArrowUp") {
                    on choose: previous_week(c)
                }
                ui.MenuItem(std.say("Next week"), key: "ArrowDown") {
                    on choose: next_week(c)
                }
            }
        }
        ui.PopoverButton(
            std.say("Pick a day"),
            icon: .calendar_days,
            icon_only: true,
            side: .below,
        ) {
            ui.DatePicker(
                bind: picked,
                label: std.say("Pick a day"),
                marked: c.events.filter(e -> not e.cancelled).map(e -> e.day.iso()),
            ) {
                on change(at): go_to_day(c, at)
            }
        }
    }
}

/// The selected day belongs to this view. Send it with the press so the workspace
/// need not have followed the window's navigation. A day alone would mean all day.
template view dated_event_button(c: Calendars) {
    let anchor = c.anchor_at
    ui.Button(
        "New event",
        icon: .calendar_plus,
        icon_only: space.compact,
        key: "N",
        keys: ["Ctrl+N"],
        role: .primary,
    ) {
        on press: if anchor == Time("1970-01-01T00:00:00Z") {
            new_event(c)
        } else {
            new_event(c, day: .some(anchor.day()), at: .some(quarter_on(anchor, now)))
        }
    }
}

template view timeline_controls(c: Calendars, place: Text, picked: State<Option<Date>>) {
    // The sidebar already switches between periods. Keep the navigation
    // beside quick entry on wide windows, with a full line each on phones.
    row(gap: .related, padding: .related, align: .center, wrap: true) {
        period_bar(c, place, picked)
        if not month_schedule(place, space.width * space.rem) {
            stack(fill, min: 14rem) {
                std.add_entry(
                    if space.width < 64.0 {
                        // Leave room for the navigator and date controls beside the example.
                        std.say("New event")
                    } else {
                        std.say("New event, such as Lunch with Sam Friday at 1pm")
                    },
                    quick_add(c),
                )
            }
        }
    }
}

/// The timeline: the week's seven days or one day, its events at their hours and what is all
/// day over them, moved and resized where they stand, and a press on a free hour making one.
///
/// A repeating event that is moved or resized asks, where it was dropped, whether the change is
/// this date's alone or the rest of the series'.
view timeline(
    c: Calendars,
    chosen: Option<Calendar>,
    searched: Text,
    hidden: Text,
    place: Text,
    picked: State<Option<Date>>,
    navigate: Action,
) {
    state zoom: Float = 1.0
    // A repeating event that is moved or resized asks where it was dropped whether the change is
    // that date's alone or the rest of the series'.
    state asked: Option<Event> = .none
    state asked_from: Option<Time> = .none
    state asked_to: Option<Time> = .none
    state asked_end: Option<Time> = .none
    let day = c.anchor_at.day()
    let first = if place == "day" {
        day
    } else if place == "month" { first_of_month(day).start_of_week() } else { day.start_of_week() }
    let last = if place == "day" {
        day
    } else if place == "month" {
        first_of_month(day).start_of_week() + 41d
    } else { day.start_of_week() + 6d }
    let shown = between(c, chosen, first, last, hidden).filter(e -> named(e, searched))
    let repeats = repeating_in(c, chosen, hidden).filter(e -> named(e, searched))
    stack(gap: .related, fill: true) {
        timeline_controls(c, place, picked)
        // The timeline draws the hours, the all-day lane, the month's bars and the now line; in a
        // window too short for all its hours it scrolls under the bar that keeps it there.
        ui.Scroll(fill: 1.0, fill_height: true) {
            ui.Timeline(
                label: std.say("Calendar"),
                range: if place == "day" {
                    .day
                } else if place == "month" { .month } else { .week },
                start: c.anchor_at,
                zoom: zoom,
            ) {
                on created(start: Time, end: Time): new_between(c, start, end)
                on open_day(day: Time): navigate.then(go_to_day(c, day))
                on zoomed(z: Float): set(zoom, z)
                for e in shown {
                    timeline_item(e, place, asked, asked_from, asked_to, asked_end)
                }
                for e in repeats {
                    for at in meets(e, first, last).filter(t -> t != starts(e)) {
                        timeline_occurrence(e, at, asked, asked_from, asked_to, asked_end)
                    }
                }
            }
        }
        if let e = asked {
            if e.recurrence != "" {
                let from = asked_from ?? starts(e)
                let to = asked_to ?? starts(e)
                let end = asked_end ?? to + (ends(e) - starts(e))
                ui.Popover(label: std.say("{e.title} repeats"), open: true, side: .below) {
                    on dismiss: set(asked, .none)
                    stack(gap: .related) {
                        ui.Button(std.say("Only this date"), icon: .calendar) {
                            on press: move_occurrence(e, from, to, end).then(set(asked, .none))
                        }
                        ui.Button(std.say("This and all following"), icon: .arrow_right) {
                            on press: move_following(e, from, to, end).then(set(asked, .none))
                        }
                    }
                }
            }
        }
    }
}

/// One event as the timeline draws it: where it starts and ends (a whole-day event on its dates
/// where the reader is, whatever zone wrote it), its colour as the theme's own
/// series tone, and what pressing, moving or resizing it does.
template view timeline_item(
    e: Event,
    place: Text,
    asked: State<Option<Event>>,
    asked_from: State<Option<Time>>,
    asked_to: State<Option<Time>>,
    asked_end: State<Option<Time>>,
) {
    let colour = event_colour(e)
    let others = calendar.calendars.filter(k -> e.calendar != .some(k))
    ui.TimelineItem(
        e,
        title: e.title,
        start: if e.all_day { midnight(e.day, calendar.anchor_at) } else { starts(e) },
        end: if e.all_day { midnight(e.end_day, calendar.anchor_at) } else { ends(e) },
        all_day: e.all_day,
        location: e.location,
        tone: if colour == "indigo" {
            .first
        } else if colour == "emerald" {
            .third
        } else if colour == "amber" {
            .second
        } else if colour == "red" {
            .sixth
        } else if colour == "blue" {
            .seventh
        } else if colour == "violet" { .fourth } else { .neutral },
    ) {
        on pressed(item: Event): open(item)
        on moved(item: Event, start: Time): dropped(item, start, place)
            .then(set(asked, item))
            .then(set(asked_to, start))
        on resized(item: Event, end_at: Time): ended(item, end_at)
            .then(set(asked, item))
            .then(set(asked_end, end_at))
        menu: {
            ui.MenuItem(std.say("Open"), icon: .external_link) {
                on choose: open(e)
            }
            if not others.is_empty() {
                ui.MenuSeparator()
                for k in others {
                    ui.MenuItem(std.say("Move to {k.name}"), icon: .calendar) {
                        on choose: move_to_calendar(e, .some(k), .none)
                    }
                }
            }
            ui.MenuSeparator()
            ui.MenuItem(std.say("Duplicate"), icon: .copy) {
                on choose: duplicate(e)
            }
            ui.MenuItem(std.say("Delete event"), icon: .trash, destructive: true) {
                on choose: remove(e)
            }
        }
    }
}

/// One date a series meets, as the timeline draws it: the series at that date's time, a whole-day
/// one on its days where the reader is, and the question its move or resize asks.
template view timeline_occurrence(
    e: Event,
    at: Time,
    asked: State<Option<Event>>,
    asked_from: State<Option<Time>>,
    asked_to: State<Option<Time>>,
    asked_end: State<Option<Time>>,
) {
    let colour = event_colour(e)
    let others = calendar.calendars.filter(k -> e.calendar != .some(k))
    ui.TimelineItem(
        e,
        title: e.title,
        start: if e.all_day {
            midnight(day_of(e, at), calendar.anchor_at)
        } else { at },
        end: if e.all_day {
            midnight(day_of(e, at + (ends(e) - starts(e)) - 1h), calendar.anchor_at)
        } else { at + (ends(e) - starts(e)) },
        all_day: e.all_day,
        location: e.location,
        tone: if colour == "indigo" {
            .first
        } else if colour == "emerald" {
            .third
        } else if colour == "amber" {
            .second
        } else if colour == "red" {
            .sixth
        } else if colour == "blue" {
            .seventh
        } else if colour == "violet" { .fourth } else { .neutral },
    ) {
        on pressed(item: Event): open(item)
        on moved(item: Event, start: Time): set(asked, item)
            .then(set(asked_from, at))
            .then(set(asked_to, start))
        on resized(item: Event, end_at: Time): set(asked, item)
            .then(set(asked_from, at))
            .then(set(asked_end, end_at))
        menu: {
            ui.MenuItem(std.say("Open"), icon: .external_link) {
                on choose: open(e)
            }
            if not others.is_empty() {
                ui.MenuSeparator()
                for k in others {
                    ui.MenuItem(std.say("Move to {k.name}"), icon: .calendar) {
                        on choose: move_to_calendar(e, .some(k), .none)
                    }
                }
            }
            ui.MenuSeparator()
            ui.MenuItem(std.say("Duplicate"), icon: .copy) {
                on choose: duplicate(e)
            }
            ui.MenuItem(std.say("Cancel this date"), icon: .x, destructive: true) {
                on choose: cancel_occurrence(e, at)
            }
        }
    }
}

/// What is coming, by day: the events of each day and the tasks due on it, with the controls
/// that walk the agenda a week at a time and the entry that adds an event at the foot.
view agenda(
    c: Calendars,
    chosen: Option<Calendar>,
    searched: Text,
    hidden: Text,
    place: Text,
    accounts: Action,
    month_list: Bool = false,
) {
    // The next three weeks, from the day the window stands on; the week a phone shows is the
    // seven days it holds.
    let from = if month_list {
        first_of_month(c.anchor_at.day())
    } else if place == "week" { c.anchor_at.day().start_of_week() } else { c.anchor_at.day() }
    let to = if month_list {
        first_of_month(from + 32d) - 1d
    } else if place == "week" { from + 6d } else if place == "month" { from } else { from + 20d }
    // A selected date can precede today. Include ongoing events and expand each series once.
    let coming = if place == "month" {
        between(c, chosen, from, to, hidden).filter(e -> e.recurrence == "")
            + repeating_in(c, chosen, hidden).filter(e -> not e.cancelled)
    } else if let k = chosen {
        c.events.matching(Event.coming, Event.calendar(k)).filter(e -> kept(e, hidden))
    } else {
        c.events.matching(Event.coming).filter(e -> kept(e, hidden))
    }
    let moments_shown = coming.flat_map(
        e -> moments(e, from, to)
            .map(
                at -> Moment(
                    event: e,
                    at: at,
                    day: if place == "month" and day_of(e, at) < from {
                        from
                    } else { day_of(e, at) },
                ),
            ),
    )
    let shown = moments_shown.filter(r -> found(r, searched))
    // The tasks due in the same days, each on the day it is due: what is coming is the day's
    // work, not only what stands on a calendar.
    let due = c.tasks.filter(
        t -> t.parent == .none and task_in(t, from, to) and task_named(t, searched),
    )
    // One row after another, each under the day it stands on: the shared list draws the day's
    // band and holds the rows to the room the window leaves them. A phone's week names every day
    // it holds, with a quiet word for the ones nothing stands on, so the seven days read as one
    // week and not as a list of what happens to be there.
    let rows = agenda_rows(from, to, shown, due, week: place != "agenda" and not month_list)
    // What each account's server says of itself stands over the days, and the list takes the
    // rest of the column, the entry at its foot: the shared list holds the rows to the room the
    // window leaves, however many days they fill.
    stack(gap: .related, fill: true) {
        account_notices(c, accounts)
        ui.Docked(fill: 1.0) {
            foot: {
                if place == "month" {
                    if space.height * space.rem >= 680.0 {
                        std.add_entry(std.say("New event"), quick_add(c))
                    }
                } else {
                    stack {
                        std.add_entry(std.say("New event"), new_event(c))
                    }
                }
            }
            if rows.is_empty() {
                ui.EmptyState(
                    if place == "month" {
                        std.say("No entries shown")
                    } else {
                        std.say("No entries shown for the next three weeks")
                    },
                    icon: .calendar,
                )
            } else {
                ui.VirtualList(
                    name: std.say("What is coming"),
                    in_column: true,
                    narrow: space.compact,
                ) {
                    on activate(x: Event): open(x)
                    // A day's events and its tasks are rows of the one list, each naming
                    // the record it stands for so pressing it opens that record's page.
                    for r in rows {
                        if let e = r.event {
                            ui.ListItem(
                                item: e,
                                group: group_words(r.day),
                                group_date: r.day.iso(),
                                presence: lenses(e).find(l -> not l.mine)?.who,
                            ) {
                                agenda_event(e, r.at)
                            }
                        } else if let t = r.task {
                            ui.ListItem(
                                item: t,
                                group: group_words(r.day),
                                group_date: r.day.iso(),
                                done: t.done,
                                presence: lenses(t).find(l -> not l.mine)?.who,
                            ) {
                                agenda_task(t)
                            }
                        } else {
                            // The day holds nothing: it keeps its band, with one quiet row,
                            // so the week reads as its seven days.
                            ui.ListItem(group: group_words(r.day), group_date: r.day.iso()) {
                                agenda_nothing()
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What is coming, day by day: each day's events at their moments, then the tasks due on it.
/// `week` names every day of the range: a day nothing stands on keeps its band with one quiet
/// row, so the days read as the days they are.
fn agenda_rows(
    from: Date,
    to: Date,
    shown: List<Moment>,
    due: List<Task>,
    week: Bool,
) -> List<AgendaRow> {
    let rows: List<AgendaRow> = []
    for day in days_between(from, to) {
        let day_rows: List<AgendaRow> = []
        for r in shown.filter(x -> x.day == day).sort_by(.at) {
            day_rows = day_rows + [AgendaRow(day: day, event: .some(r.event), at: r.at)]
        }
        for t in due.filter(x -> x.due == .some(day)).sort_by(.title) {
            day_rows = day_rows + [AgendaRow(day: day, task: .some(t))]
        }
        if day_rows.is_empty() {
            if week {
                rows = rows + [AgendaRow(day: day, empty: true)]
            }
        } else {
            rows = rows + day_rows
        }
    }
    rows
}

/// A day's band as a person reads it: the day in their own date style, never the stored ISO.
fn group_words(day: Date) -> Text {
    "{day}"
}

/// One row of what is coming, under the day it stands on.
type AgendaRow {
    /// The day whose band it stands under.
    day: Date
    /// The event at one of its moments, where the row is one.
    event: Option<Event> = .none
    /// The task due that day, where the row is one.
    task: Option<Task> = .none
    /// The moment an event's row stands at; the day's midnight for a task.
    at: Time = Time("1970-01-01T00:00:00Z")
    /// The day holds nothing: its one row says so, quietly.
    empty: Bool = false
}

/// A day that holds nothing: one quiet row, so its band still stands in the week.
view agenda_nothing() {
    row {
        ui.Text(std.say("No entries shown"), role: .caption, secondary: true)
    }
}

/// The same series as the calendar in the sidebar and on the timeline.
/// An event without a colour keeps its calendar glyph.
fn event_series(e: Event) -> Option<Int> {
    let colour = event_colour(e)
    if colour == "indigo" {
        .some(0)
    } else if colour == "amber" {
        .some(1)
    } else if colour == "emerald" {
        .some(2)
    } else if colour == "violet" {
        .some(3)
    } else if colour == "red" { .some(5) } else if colour == "blue" { .some(6) } else { .none }
}

view agenda_event(e: Event, at: Time) {
    ui.ListRow(
        e.title,
        icon: .calendar,
        chart_index: event_series(e),
        secondary: e.location,
        wrap_title: true,
        meta: event_hours(e, at),
    )
}

/// The tasks: the list chosen in the sidebar, its entry under the title, each opening where it
/// stands.
view tasks(c: Calendars, smart: Text, project: Option<Project>, searched: Text) {
    let found = if let p = project {
        c.tasks.matching(Task.project(p))
    } else if smart == "inbox" {
        c.tasks.matching(Task.inbox)
    } else if smart == "upcoming" {
        c.tasks.matching(Task.upcoming)
    } else if smart == "done" { c.tasks.matching(Task.done) } else { c.tasks.matching(Task.today) }
    let listed = if searched.is_empty() { found } else { found.matching(searched) }
    let title = if let p = project { p.name } else { task_list_name(smart) }
    let placeholder = if let p = project { "New task in {p.name}" } else { "New task" }
    stack(gap: .none, fill: true) {
        stack(padding: .section, gap: .related) {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text(std.say("{title} in Calendar"), role: .title)
                spacer()
                ui.Button(std.say("Open Tasks app"), icon: .external_link, role: .plain) {
                    on press: session.open_app(app: "so.tilo.tasks")
                }
            }
            std.add_entry(
                placeholder,
                new_task(c, p: project, due: if project == .none and smart == "today" { today }),
            )
        }
        ui.Docked(fill: 1.0) {
            if listed.is_empty() {
                ui.EmptyState(std.say("No Calendar tasks shown"), icon: .list_checks)
            } else {
                // The steps stand nested under the task they belong to, and a task's row says
                // how many of them are done.
                std.list(listed.sort_by(.due), tree: true) { (t, who) ->
                    ui.ListItem(
                        item: t,
                        presence: who,
                        done: t.done,
                        opens: false,
                        parent: t.parent,
                        parent_title: t.parent?.title,
                        progress: steps_progress(c, t),
                    ) {
                        task_row(t, project)
                        detail: {
                            task_body(c, t)
                        }
                    }
                }
            }
        }
    }
}

/// A task as the agenda draws it: its box, its title, its project and how much it matters.
view agenda_task(t: Task) {
    row(
        t.title,
        checkbox: t.done,
        check: check_task(t),
        secondary: if let p = t.project { p.name } else { "" },
        meta: if t.priority != .none { priority_name(t.priority) } else { "" },
    )
}

/// A task as a row: its box, its title, and what it waits on.
view task_row(t: Task, project: Option<Project>) {
    row(
        t.title,
        checkbox: t.done,
        check: check_task(t),
        secondary: if t.project != project { t.project?.name },
        note: if let p = t.parent { std.say("A step of {p.title}") },
        meta: t.due,
        mark: if t.priority != .none { .flag },
    )
}

/// A task where it stands: what it is, when it is due, how much it matters, its project, and
/// the steps under it.
template view task_body(c: Calendars, t: Task) {
    state step: Text = ""
    stack(gap: .group) {
        stack(gap: .related) {
            row(gap: .related, align: .start) {
                ui.Checkbox(bind: t.done) {
                    on check: check_task(t)
                }
                ui.TextInput(
                    bind: t.title,
                    placeholder: std.say("What to do"),
                    title: true,
                    fill: 1.0,
                )
            }
            stack(lead: 1) {
                std.origin(t)
                ui.BlockEditor(
                    bind: t.notes,
                    placeholder: std.say("Anything worth remembering about it."),
                )
            }
        }
        std.body() {
            // The day it is due on, how much it matters and the person it is for stand as the
            // row's own facts, each picked where it is read; the project it is filed under is
            // the one fact a page chooses from the workspace's projects.
            facts(t) {
                ui.MenuButton(t.project?.name ?? std.say("Inbox"), icon: .folder) {
                    ui.MenuItem(std.say("Inbox"), icon: .inbox, checked: t.project == .none) {
                        on choose: file_task(t, .none)
                    }
                    for p in c.projects {
                        ui.MenuItem(p.name, icon: .folder, checked: t.project == .some(p)) {
                            on choose: file_task(t, .some(p))
                        }
                    }
                }
            }
            section(std.say("Steps")) {
                for x in c.tasks.filter(x -> x.parent == t) {
                    row(gap: .related) {
                        ui.Checkbox(bind: x.done) {
                            on check: check_task(x)
                        }
                        ui.Text(x.title, fill: 1.0)
                        if let due = x.due {
                            ui.Text("{due}", role: .caption, secondary: true)
                        }
                    }
                }
                ui.TextInput(bind: step, placeholder: std.say("Add a step")) {
                    on submit: add_step(c, t, step).then(set(step, ""))
                }
            }
            std.linked(t)
        }
    }
}

/// An event in a list as it stands on its own: what it is called, where, and the time it starts
/// at.
view event_row(e: Event) {
    ui.ListRow(title: e.title, secondary: e.location, item: e, icon: .calendar, motion: .brisk) {
        trailing: {
            ui.Time(starts(e), role: .caption, secondary: true, clock: true)
        }
    }
}

/// A task as a page of its own, where a list opens it in front of the window.
view task_page(t: Task) {
    std.document(t) {
        task_body(calendar, t)
    }
}

/// One date of a series as a page of its own: the event it stands for.
view moment_page(r: Moment) {
    std.document(r.event) {
        event_body(r.event)
    }
}

/// An event as a page of its own.
view event_page(e: Event) {
    std.document(e) {
        event_body(e)
    }
}

/// An event where it stands: what it is, when it is, who is coming, and what was written of it.
template view event_body(e: Event) {
    state guest: Text = ""
    state every: Text = ""
    state times: Text = ""
    state category: Text = ""
    state organiser: Text = ""
    state editing_organiser: Bool = false
    state at_time: Option<Time> = Time.from_wall("floating", e.start)
    state to_time: Option<Time> = Time.from_wall("floating", e.end)
    stack(gap: .group) {
        stack(gap: .related) {
            ui.TextInput(bind: e.title, placeholder: std.say("Event title"), title: true)
            stack {
                // An event nothing was put in yet was made from nothing: its origin has nothing
                // to say, and its page asks the store nothing for it. Once something is written,
                // the origin stands where it does.
                if not pristine(e) {
                    std.origin(e)
                }
                ui.BlockEditor(bind: e.body, placeholder: std.say("What is it about?"))
                if e.notes != "" {
                    ui.Text(e.notes, secondary: true)
                }
            }
        }
        stack(gap: .group) {
            stack(gap: .group) {
                // A day and its time stay together. The end is editable directly,
                // including when a meeting crosses midnight.
                ui.Card {
                    stack(gap: .related, align: .stretch) {
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Toggle(bind: e.all_day, label: std.say("All day")) {
                                on check: if e.all_day { give_hours(e) } else { make_all_day(e) }
                            }
                            spacer()
                            ui.MenuButton(zone_label(e), icon: .globe, role: .plain) {
                                ui.MenuItem(
                                    std.say("Local time"),
                                    icon: .globe,
                                    checked: zone_of(e) == "floating" or zone_of(e) == "",
                                ) {
                                    on choose: set_zone(e, "floating")
                                }
                                ui.MenuItem(
                                    std.say("UTC"),
                                    icon: .globe,
                                    checked: zone_of(e) == "UTC",
                                ) {
                                    on choose: set_zone(e, "UTC")
                                }
                            }
                        }
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Text(std.say("Starts"), role: .label)
                            spacer()
                            if e.all_day {
                                ui.DateField(bind: e.day, label: std.say("Starts")) {
                                    on change(at): change_day(e, at)
                                }
                            } else {
                                ui.DateField(
                                    bind: e.day,
                                    label: std.say("Starts"),
                                    at: e.start.slice(11, 16),
                                ) {
                                    on change(at): change_day(e, at)
                                    time: {
                                        ui.TimeField(bind: at_time) {
                                            on change(at): change_clock(e, at, false)
                                        }
                                    }
                                }
                            }
                        }
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Text(std.say("Ends"), role: .label)
                            spacer()
                            if e.all_day {
                                ui.DateField(bind: e.end_day, label: std.say("Ends")) {
                                    on change(at): move_end_day(e, at)
                                }
                            } else {
                                ui.DateField(
                                    bind: e.end_day,
                                    label: std.say("Ends"),
                                    at: e.end.slice(11, 16),
                                ) {
                                    on change(at): move_end_day(e, at)
                                    time: {
                                        ui.TimeField(bind: to_time) {
                                            on change(at): change_clock(e, at, true)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                ui.TextInput(
                    bind: e.location,
                    placeholder: std.say("Add a place"),
                    placeholder_icon: .map_pin,
                )
                if e.location.starts_with("https://") or e.location.starts_with("http://") {
                    ui.Link(e.location, label: std.say("Join link"))
                }
                row(gap: .related, align: .center, wrap: true) {
                    ui.MenuButton(
                        if e.recurrence_every > 1 {
                            std.say("Repeat")
                        } else if e.repeat == .daily {
                            std.say("Every day")
                        } else if e.repeat == .weekly {
                            std.say("Every week")
                        } else if e.repeat == .monthly {
                            std.say("Every month")
                        } else if e.repeat == .yearly {
                            std.say("Every year")
                        } else { std.say("Repeat") },
                        icon: .repeat,
                        role: .plain,
                    ) {
                        ui.MenuItem(
                            std.say("Every day"),
                            icon: .repeat,
                            checked: e.repeat == .daily,
                        ) {
                            on choose: repeat(e, .daily)
                        }
                        ui.MenuItem(
                            std.say("Every week"),
                            icon: .repeat,
                            checked: e.repeat == .weekly,
                        ) {
                            on choose: repeat(e, .weekly)
                        }
                        ui.MenuItem(
                            std.say("Every month"),
                            icon: .repeat,
                            checked: e.repeat == .monthly,
                        ) {
                            on choose: repeat(e, .monthly)
                        }
                        ui.MenuItem(
                            std.say("Every year"),
                            icon: .repeat,
                            checked: e.repeat == .yearly,
                        ) {
                            on choose: repeat(e, .yearly)
                        }
                        ui.MenuItem(std.say("Does not repeat"), icon: .x) {
                            on choose: repeat_off(e)
                        }
                    }
                    ui.MenuButton(
                        if e.remind_min < 0 {
                            std.say("Remind")
                        } else if e.remind_min == 0 {
                            std.say("At the start")
                        } else if e.remind_min == 60 {
                            std.say("An hour before")
                        } else if e.remind_min == 1440 {
                            std.say("A day before")
                        } else { std.say("{e.remind_min} min before") },
                        icon: .bell,
                        role: .plain,
                    ) {
                        ui.MenuItem(
                            std.say("At the start"),
                            icon: .bell,
                            checked: e.remind_min == 0,
                        ) {
                            on choose: remind_at_start(e)
                        }
                        ui.MenuItem(std.say("5 minutes before"), icon: .bell) {
                            on choose: remind_before(e, 5)
                        }
                        ui.MenuItem(std.say("10 minutes before"), icon: .bell) {
                            on choose: remind_before(e, 10)
                        }
                        ui.MenuItem(std.say("15 minutes before"), icon: .bell) {
                            on choose: remind_before(e, 15)
                        }
                        ui.MenuItem(std.say("30 minutes before"), icon: .bell) {
                            on choose: remind_before(e, 30)
                        }
                        ui.MenuItem(std.say("An hour before"), icon: .bell) {
                            on choose: remind_before(e, 60)
                        }
                        ui.MenuItem(std.say("A day before"), icon: .bell) {
                            on choose: remind_before(e, 1440)
                        }
                        ui.MenuItem(
                            std.say("No reminder"),
                            icon: .bell_off,
                            checked: e.remind_min < 0,
                        ) {
                            on choose: remind_off(e)
                        }
                    }
                    spacer()
                    if pristine(e) {
                        ui.Button(std.say("Discard"), icon: .trash, role: .plain) {
                            on press: discard_draft(e)
                        }
                    } else {
                        ui.MenuButton(std.say("Move"), icon: .arrow_right, role: .plain) {
                            ui.MenuItem(std.say("Tomorrow"), icon: .arrow_right) {
                                on choose: move_to_day(e, e.day + 1d)
                            }
                            ui.MenuItem(std.say("Next week"), icon: .arrow_right) {
                                on choose: move_to_day(e, e.day + 1w)
                            }
                        }
                    }
                }
                if let other = clashing(calendar, e).first() {
                    ui.Text(std.say("Overlaps {other}"), role: .caption, secondary: true)
                }
            }
            if e.recurrence != "" {
                ui.Card {
                    stack(gap: .related, align: .stretch) {
                        row(gap: .related, align: .center, wrap: true) {
                            ui.Text(
                                if e.repeat == .daily {
                                    std.say("Interval in days")
                                } else if e.repeat == .monthly {
                                    std.say("Interval in months")
                                } else if e.repeat == .yearly {
                                    std.say("Interval in years")
                                } else { std.say("Interval in weeks") },
                                role: .label,
                            )
                            spacer()
                            stack(min: 7rem, max: 7rem) {
                                ui.TextInput(
                                    bind: every,
                                    placeholder: "{e.recurrence_every}",
                                    lines: 1,
                                ) {
                                    on submit: repeat_every_text(e, every).then(set(every, ""))
                                }
                            }
                        }
                        if e.repeat == .weekly or e.repeat == .weekdays {
                            let selected = selected_weekdays(e)
                            row(gap: .tight, wrap: true) {
                                for day in ["MO", "TU", "WE", "TH", "FR", "SA", "SU"] {
                                    ui.Chip(
                                        weekday_name(day, true),
                                        description: weekday_name(day, false),
                                        selected: selected.contains(day),
                                    ) {
                                        on press: toggle_weekday(e, day)
                                    }
                                }
                            }
                        }
                        // Offer both ways to end an open series. Once set, clearing the
                        // limit brings the other choice back. Keep both editable on import.
                        if e.recurrence_count == .none or e.recurrence_until != .none {
                            row(gap: .related, align: .center, wrap: true) {
                                ui.Text(std.say("Until"), role: .label)
                                spacer()
                                row(gap: .tight, align: .center) {
                                    ui.DateField(
                                        bind: e.recurrence_until,
                                        label: std.say("Repeat until"),
                                    ) {
                                        on change(at): repeat_until_at(e, at)
                                    }
                                    if e.recurrence_until != .none {
                                        ui.Button(
                                            std.say("Clear"),
                                            icon: .x,
                                            icon_only: true,
                                            accessible_name: std.say("No end"),
                                        ) {
                                            on press: repeat_until(e, .none)
                                        }
                                    }
                                }
                            }
                        }
                        if e.recurrence_until == .none or e.recurrence_count != .none {
                            row(gap: .related, align: .center, wrap: true) {
                                ui.Text(std.say("Times"), role: .label)
                                spacer()
                                row(gap: .tight, align: .center) {
                                    stack(min: 7rem, max: 7rem) {
                                        ui.TextInput(
                                            bind: times,
                                            placeholder: if let count = e.recurrence_count {
                                                "{count}"
                                            } else { std.say("No end") },
                                            lines: 1,
                                        ) {
                                            on submit: repeat_count_text(e, times)
                                                .then(
                                                    set(times, ""),
                                                )
                                        }
                                    }
                                    if e.recurrence_count != .none {
                                        ui.Button(
                                            std.say("Clear"),
                                            icon: .x,
                                            icon_only: true,
                                            accessible_name: std.say("Clear count"),
                                        ) {
                                            on press: repeat_count(e, .none).then(set(times, ""))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if e.recurrence != "" {
                section(std.say("Occurrences")) {
                    for at in meets(e, calendar.anchor_at.day(), calendar.anchor_at.day() + 30d)
                        .take(6) {
                        let day = day_of(e, at)
                        let cancelled = if let o = apart(e, at) { o.cancelled } else { false }
                        ui.ListRow(
                            "{day}",
                            secondary: if cancelled { std.say("Cancelled") } else { "" },
                        ) {
                            trailing: {
                                ui.MenuButton(std.say("This date"), icon: .calendar) {
                                    if cancelled {
                                        ui.MenuItem(std.say("Restore this date"), icon: .undo_2) {
                                            on choose: restore_occurrence(e, at)
                                        }
                                    } else {
                                        ui.MenuItem(std.say("Cancel this date"), icon: .x) {
                                            on choose: cancel_occurrence(e, at)
                                        }
                                    }
                                    ui.MenuItem(std.say("Skip this date"), icon: .calendar) {
                                        on choose: skip_date(e, day)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section(std.say("Guests")) {
                if e.attendees.len() > 1 {
                    let yes = e.attendees.filter(g -> g.status == "accepted").len()
                    let maybe = e.attendees.filter(g -> g.status == "tentative").len()
                    let no = e.attendees.filter(g -> g.status == "declined").len()
                    let pending = e.attendees.len() - yes - maybe - no
                    ui.Facts {
                        if yes > 0 {
                            ui.Fact(std.say("{yes} accepted"))
                        }
                        if maybe > 0 {
                            ui.Fact(std.say("{maybe} maybe"))
                        }
                        if no > 0 {
                            ui.Fact(std.say("{no} declined"))
                        }
                        if pending > 0 {
                            ui.Fact(std.say("{pending} awaiting"))
                        }
                    }
                }
                stack(gap: .none, align: .stretch) {
                    // Who called the meeting stands with the people it is called to, not with what
                    // the event is filed under.
                    if e.organizer != "" and not editing_organiser {
                        ui.ListRow(e.organizer, secondary: std.say("Organiser"), wrap_title: true) {
                            leading: {
                                ui.Avatar(name: e.organizer)
                            }
                            trailing: {
                                ui.Button(
                                    "",
                                    icon: .pencil,
                                    icon_only: true,
                                    accessible_name: std.say("Edit organiser"),
                                ) {
                                    on press: set(organiser, e.organizer)
                                        .then(
                                            set(editing_organiser, true),
                                        )
                                }
                            }
                        }
                    } else {
                        row(align: .center, gap: .tight) {
                            stack(fill) {
                                ui.TextInput(
                                    bind: organiser,
                                    placeholder: std.say("Organiser's email address"),
                                    placeholder_icon: .mail,
                                    autofocus: editing_organiser,
                                ) {
                                    on submit: organize(e, organiser)
                                        .then(
                                            set(organiser, ""),
                                        )
                                        .then(
                                            set(editing_organiser, false),
                                        )
                                }
                            }
                            if editing_organiser or organiser != "" {
                                ui.Button(
                                    "",
                                    icon: .check,
                                    icon_only: true,
                                    accessible_name: std.say("Save organiser"),
                                ) {
                                    on press: organize(e, organiser)
                                        .then(
                                            set(organiser, ""),
                                        )
                                        .then(
                                            set(editing_organiser, false),
                                        )
                                }
                                ui.Button(
                                    "",
                                    icon: .x,
                                    icon_only: true,
                                    accessible_name: std.say("Cancel"),
                                ) {
                                    on press: set(organiser, "").then(set(editing_organiser, false))
                                }
                            }
                        }
                    }
                    for g in e.attendees {
                        let said = if g.status == "accepted" {
                            std.say("Accepted")
                        } else if g.status == "tentative" {
                            std.say("Maybe")
                        } else if g.status == "declined" {
                            std.say("Declined")
                        } else { std.say("Awaiting response") }
                        let name = if g.name == "" { g.email } else { g.name }
                        ui.ListRow(
                            name,
                            secondary: if name == g.email { "" } else { g.email },
                            meta: said,
                            meta_tone: if g.status == "accepted" {
                                .success
                            } else if g.status == "tentative" { .warning } else { .neutral },
                            wrap_title: true,
                            motion: .brisk,
                        ) {
                            leading: {
                                ui.Avatar(name: name)
                            }
                            trailing: {
                                ui.MenuButton(
                                    std.say("Guest options for {name}"),
                                    icon: .ellipsis,
                                    icon_only: true,
                                    role: .plain,
                                ) {
                                    ui.MenuItem(
                                        std.say("Accepted"),
                                        icon: .check,
                                        checked: g.status == "accepted",
                                    ) {
                                        on choose: if own_guest(e, g) {
                                            answer_and_tell(e, g, "accepted")
                                        } else { answer(e, g, "accepted") }
                                    }
                                    ui.MenuItem(
                                        std.say("Declined"),
                                        icon: .x,
                                        checked: g.status == "declined",
                                    ) {
                                        on choose: if own_guest(e, g) {
                                            answer_and_tell(e, g, "declined")
                                        } else { answer(e, g, "declined") }
                                    }
                                    ui.MenuItem(
                                        std.say("Maybe"),
                                        icon: .circle_help,
                                        checked: g.status == "tentative",
                                    ) {
                                        on choose: if own_guest(e, g) {
                                            answer_and_tell(e, g, "tentative")
                                        } else { answer(e, g, "tentative") }
                                    }
                                    ui.MenuSeparator()
                                    ui.MenuItem(std.say("Invite by mail"), icon: .mail) {
                                        on choose: invite_by_mail(e, g)
                                    }
                                    ui.MenuItem(std.say("Remove guest"), icon: .x) {
                                        on choose: uninvite(e, g)
                                    }
                                }
                            }
                        }
                    }
                }
                // Anyone the workspace's address book knows, invited by the name and address the
                // book keeps; a guest the book does not know is typed by their address.
                if book_has_email(contacts.book) {
                    ui.MenuButton(std.say("From Contacts"), icon: .user_plus) {
                        for who in contacts.book.contacts {
                            for reach in who.emails {
                                if reach.value != ""
                                    and not e.attendees.any(g -> g.email == reach.value) {
                                    ui.MenuItem(who.name, icon: .user, description: reach.value) {
                                        on choose: invite(e, who.name, reach.value)
                                    }
                                }
                            }
                        }
                    }
                }
                ui.TextInput(
                    bind: guest,
                    placeholder: std.say("Invite by email address"),
                    placeholder_icon: .user_plus,
                ) {
                    on submit: invite(e, guest, guest).then(set(guest, ""))
                }
            }
            section(std.say("Filed under")) {
                row(gap: .related, align: .center, wrap: true) {
                    ui.MenuButton(
                        e.calendar?.name ?? std.say("My calendar"),
                        icon: .calendar,
                        role: .plain,
                    ) {
                        for k in calendar.calendars {
                            ui.MenuItem(k.name, icon: .calendar, checked: e.calendar == .some(k)) {
                                on choose: file_in(e, k)
                            }
                        }
                    }
                    ui.MenuButton(std.say("Colour"), icon: .palette, role: .plain) {
                        for tone in [
                            "",
                            "indigo",
                            "emerald",
                            "amber",
                            "red",
                            "blue",
                            "violet",
                            "slate",
                        ] {
                            ui.MenuItem(
                                if tone == "" {
                                    std.say("Its calendar's colour")
                                } else { color_label(tone) },
                                icon: if tone == "" { .x } else { .palette },
                                checked: e.color == tone,
                            ) {
                                on choose: if tone == "" {
                                    clear_event_color(e)
                                } else { set_event_color(e, color_of(tone)) }
                            }
                        }
                    }
                    ui.MenuButton(
                        e.filed_under?.name ?? std.say("No project"),
                        icon: .folder,
                        role: .plain,
                    ) {
                        ui.MenuItem(
                            std.say("No project"),
                            icon: .x,
                            checked: e.filed_under == .none,
                        ) {
                            on choose: file_event(e, .none)
                        }
                        for p in calendar.projects.sort_by(x -> x.order) {
                            ui.MenuItem(p.name, icon: .folder, checked: e.filed_under == .some(p)) {
                                on choose: file_event(e, .some(p))
                            }
                        }
                    }
                }
                for c in e.categories {
                    ui.ListRow(c, icon: .tag) {
                        trailing: {
                            ui.Button(
                                "",
                                icon: .x,
                                icon_only: true,
                                accessible_name: std.say("Remove a category"),
                            ) {
                                on press: remove_category(e, c)
                            }
                        }
                    }
                }
                ui.TextInput(
                    bind: category,
                    placeholder: std.say("Add a category"),
                    placeholder_icon: .tag,
                ) {
                    on submit: add_category(e, category).then(set(category, ""))
                }
            }
            // Nothing links to or happened to an event nothing was put in yet: its page reads
            // none of the store for those, so it draws at once, whatever the store is doing.
            if not pristine(e) {
                std.linked(e)
            }
        }
    }
}
