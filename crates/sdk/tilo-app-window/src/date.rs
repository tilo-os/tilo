//! Dates and times as people read them, and the `date` control. A `Date` or `Time` reaches the view
//! as its ISO text with a sibling prop `<prop>:as` (`"date"` or `"time"`); [`shown`] formats it the
//! person's way, and [`shown_brief`] as a list reads it, through the toolkit's one day fact
//! (`tilo_ui_base::format::day_fact`). A day paired with the time of day it is due gives the sibling prop
//! `<prop>:time`, and the two read as one fact (`Today 09:00`). The `date` control is the toolkit's
//! [`DateField`] over the bound value, reported as ISO text (empty for no date) through the same
//! edit every bound input reports.

use crate::{UiNode, Value};
use jiff::civil::{Date, Time};
use tilo_formats::{day_of, duration_of};
use tilo_ui_base::LocalState;
use tilo_ui_base::{widget::Decorator, widget::Tone, widget::Widget};
use ui::widget::DateField;

use crate::reconcile::{EventSink, UiEvent, display};

/// The prop `name` of `node` as people read it: a date or a time in their format (a time with its
/// date), anything else as [`display`] shows it.
#[must_use]
pub fn shown(node: &UiNode, name: &str) -> Option<String> {
    let value = node.props.get(name)?;
    let text = display(value);
    if let Some(Value::Text(kind)) = node.props.get(&format!("{name}:as"))
        && kind == "date"
        && let Some(day) = day_of(&text)
        && let Some(time) = paired_time(node, name)
    {
        return Some(tilo_ui_base::format::timestamp(&day.to_datetime(time)));
    }
    formatted(node, name, tilo_ui_base::format::date)
}

/// The prop `name` of `node` as a list row reads it: the day fact (`Overdue`, `Today`, `Thursday`,
/// `Jun 29`), with the time of day the view pairs with it (`Today 09:00`); a time is
/// [`tilo_ui_base::format::list_date`], as native lists show when a message came. The day something was done
/// on (`<name>_done`) reads as the day it happened, never a day gone by. A day fact a heading over
/// the row already says is the heading's to say: the row keeps only the time of day it is due
/// (`09:00`), and says nothing where it names no time. That holds only under a heading (`under`).
#[must_use]
pub fn shown_brief(node: &UiNode, name: &str, under: Option<&str>) -> Option<String> {
    let value = node.props.get(name)?;
    let text = display(value);
    let Some(Value::Text(kind)) = node.props.get(&format!("{name}:as")) else {
        return Some(text);
    };
    let done = done_day(node, name);
    if under.is_some_and(|heading| said_by_heading(node, name, heading)) {
        return paired_time(node, name).map(tilo_ui_base::format::time);
    }
    Some(match kind.as_str() {
        "date" if done => day_of(&text).map_or(text, tilo_ui_base::format::day_done_today),
        "date" => day_of(&text).map_or(text, |day| {
            tilo_ui_base::format::day_fact_today(day, paired_time(node, name)).text
        }),
        "time" => moment_text(&text, tilo_ui_base::format::list_date).unwrap_or(text),
        "duration" => duration_of(&text).map_or(text, tilo_ui_base::format::duration),
        "span" => tilo_ui_base::format::span(&text),
        _ => text,
    })
}

/// The prop a row states the day it happened or is due in at its trailing edge, where its kind has
/// one: the fact a heading over the row can say for it.
fn trailing_day(node: &UiNode) -> Option<&'static str> {
    match crate::adapter::component_name(&node.kind)? {
        "ListRow" => Some("meta"),
        "TreeViewRow" => Some("trailing"),
        _ => None,
    }
}

fn said_by_heading(node: &UiNode, name: &str, heading: &str) -> bool {
    if trailing_day(node) != Some(name) || done_day(node, name) {
        return false;
    }
    node.props
        .get(name)
        .and_then(|value| day_of(&display(value)))
        .is_some_and(|day| says_day(heading, day))
}

/// The day the heading over the rows `node` holds says, where it heads them by a day: its `group`
/// prop. `None` where it names none, and where the group is the day a row was done on.
#[must_use]
pub fn group_heading(node: &UiNode) -> Option<String> {
    // Most nodes head nothing: they hold no day in a group at all.
    if !node.props.contains_key("group:as") || done_day(node, "group") {
        return None;
    }
    day_heading(node, "group")
}

/// The day fact without a time of day, where the prop `name` of `node` holds a day, as a heading
/// over it says it (`Today`, `Overdue since Jun 29`).
fn day_heading(node: &UiNode, name: &str) -> Option<String> {
    if !matches!(node.props.get(&format!("{name}:as")), Some(Value::Text(kind)) if kind == "date") {
        return None;
    }
    let day = day_of(&display(node.props.get(name)?))?;
    Some(tilo_ui_base::format::day_fact_today(day, None).text)
}

fn says_day(heading: &str, day: Date) -> bool {
    heading
        .trim()
        .eq_ignore_ascii_case(&tilo_ui_base::format::day_fact_today(day, None).text)
}

#[must_use]
pub fn heading_of(node: &UiNode) -> Option<String> {
    match crate::adapter::component_name(&node.kind)? {
        "Card" | "Section" | "NavShell" => {}
        _ => return None,
    }
    match node.props.get("title") {
        Some(Value::Text(words)) if !words.trim().is_empty() => Some(words.clone()),
        _ => None,
    }
}

/// The tree with each row's trailing day fact dropped where a heading over it says that day: the
/// heading says the day, and the row keeps the time of day it is due (`09:00`), or nothing where it
/// names no time.
#[must_use]
pub fn under_headings(node: UiNode) -> UiNode {
    under_heading(node, None)
}

/// The heading [`under_headings`] holds over the node at `path` (keys from `tree`'s children
/// down), as `tree`'s nodes over it say it: what a subtree read on its own stands under
/// ([`under_heading`]).
pub(crate) fn heading_at(tree: &UiNode, path: &[String]) -> Option<String> {
    let mut node = tree;
    let mut heading: Option<String> = None;
    for key in path {
        heading = heading_of(node).or_else(|| group_heading(node)).or(heading);
        node = node.children.iter().find(|child| child.key == *key)?;
    }
    heading
}

/// [`under_headings`] of a subtree that stands under `heading`.
pub(crate) fn under_heading(node: UiNode, heading: Option<&str>) -> UiNode {
    fn walk(mut node: UiNode, heading: Option<&str>) -> UiNode {
        let here = heading_of(&node)
            .or_else(|| group_heading(&node))
            .or_else(|| heading.map(str::to_owned));
        if let Some(name) = trailing_day(&node)
            && here
                .as_deref()
                .is_some_and(|heading| said_by_heading(&node, name, heading))
        {
            match paired_time(&node, name) {
                Some(time) => {
                    node.props.insert(
                        name.to_owned(),
                        Value::text(tilo_ui_base::format::time(time)),
                    );
                }
                None => {
                    node.props.remove(name);
                }
            }
            node.props.remove(&format!("{name}:as"));
            node.props.remove(&format!("{name}:time"));
        }
        node.children = node
            .children
            .into_iter()
            .map(|child| walk(child, here.as_deref()))
            .collect();
        node
    }
    walk(node, heading)
}

fn done_day(node: &UiNode, name: &str) -> bool {
    crate::reconcile::flag(node, &format!("{name}_done"))
}

/// A choice's case as a row tells it at its trailing edge, where the choice says what its cases
/// hold (`case:as`): a moment as a person reads the hour ("15:00", "Sat 09:00"), a length of time
/// as they read it ("1 hr 30 min"). `None` where the case's value is not of that kind, so a choice
/// of words shows its labels alone.
#[must_use]
pub fn shown_case(node: &UiNode, value: &str) -> Option<String> {
    let Some(Value::Text(kind)) = node.props.get("case:as") else {
        return None;
    };
    match kind.as_str() {
        "time" => moment_of(value).map(|at| tilo_ui_base::format::moment_fact(&at)),
        "duration" => duration_of(value).map(tilo_ui_base::format::duration),
        _ => None,
    }
}

/// The person's region formats (date style, 12/24-hour clock, first day of the week), as
/// installed on the toolkit's shared region state.
#[must_use]
pub fn formats() -> tilo_formats::RegionFormats {
    tilo_ui_base::format::region::current()
}

/// The localized date and clock words (`day-today`, `format-month-short`, …) for [`tilo_formats`],
/// ensuring the toolkit's catalogues are registered on this thread first.
#[must_use]
pub fn format_words() -> &'static dyn tilo_formats::Words {
    crate::i18n::ensure();
    tilo_ui_base::format::words()
}

/// The tone the prop `name` of `node` reads in, where a day is gone by ([`Tone::Danger`]); `None`
/// for anything else.
#[must_use]
pub fn shown_tone(node: &UiNode, name: &str, under: Option<&str>) -> Option<Tone> {
    let Some(Value::Text(kind)) = node.props.get(&format!("{name}:as")) else {
        return None;
    };
    // A day something was done on is history: it is never overdue.
    if kind != "date" || done_day(node, name) {
        return None;
    }
    let day = day_of(&display(node.props.get(name)?))?;
    // No tone of a day the heading over the row says: it is the heading's fact.
    if under.is_some_and(|heading| says_day(heading, day)) && trailing_day(node) == Some(name) {
        return None;
    }
    let fact = tilo_ui_base::format::day_fact_today(day, paired_time(node, name));
    (fact.tone != Tone::Neutral).then_some(fact.tone)
}

/// The time of day paired with the day `name` holds, in the person's zone: the sibling prop
/// `<name>:time`.
fn paired_time(node: &UiNode, name: &str) -> Option<Time> {
    let text = display(node.props.get(&format!("{name}:time"))?);
    moment_of(&text).map(|at| tilo_ui_base::clock::at(at).time())
}

fn formatted(node: &UiNode, name: &str, date: impl Fn(Date) -> String) -> Option<String> {
    let value = node.props.get(name)?;
    let text = display(value);
    let Some(Value::Text(kind)) = node.props.get(&format!("{name}:as")) else {
        return Some(text);
    };
    Some(match kind.as_str() {
        "date" => day_of(&text).map_or(text, date),
        "time" => moment_text(&text, tilo_ui_base::format::timestamp).unwrap_or(text),
        "duration" => duration_of(&text).map_or(text, tilo_ui_base::format::duration),
        "span" => tilo_ui_base::format::span(&text),
        _ => text,
    })
}

/// Instants follow the column's density and the person's time zone.
/// A calendar wall time keeps its own clock in both presentations.
fn moment_text(text: &str, instant: impl Fn(&jiff::Timestamp) -> String) -> Option<String> {
    if let Some(at) = moment_of(text) {
        return Some(instant(&at));
    }
    tilo_formats::wall_fact(
        formats(),
        text,
        tilo_ui_base::clock::today(),
        format_words(),
    )
}

fn moment_of(text: &str) -> Option<jiff::Timestamp> {
    tilo_failure::ignored!(
        "a value that is not an instant is shown as the text it is",
        text.parse::<jiff::Timestamp>().ok()
    )
}

/// The `date` control: a [`DateField`] following the bound value the window keeps in `value`.
pub struct DateControl {
    field: DateField,
    value: LocalState<String>,
}

impl DateControl {
    #[must_use]
    pub fn new(key: &str, value: &LocalState<String>, sink: &EventSink, optional: bool) -> Self {
        let day = value.with(|text| day_of(text));
        let sink = std::rc::Rc::clone(sink);
        let reported = value.clone();
        let edited = key.to_owned();
        let field = DateField::new(key, day, optional).on_change(move |day| {
            let text = day
                .map(|day| day.strftime("%Y-%m-%d").to_string())
                .unwrap_or_default();
            reported.set(text.clone());
            sink.push(UiEvent::Edit(edited.clone(), text));
        });
        Self {
            field,
            value: value.clone(),
        }
    }
}

impl DateControl {
    fn follow_value(&mut self) -> bool {
        let day = self.value.with(|text| day_of(text));
        if day == self.field.value() {
            return false;
        }
        self.field.set_value(day);
        true
    }
}

impl Decorator for DateControl {
    type Inner = DateField;

    fn inner(&self) -> &DateField {
        &self.field
    }

    fn inner_mut(&mut self) -> &mut DateField {
        &mut self.field
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let followed = self.follow_value();
        let inner = Widget::update(&mut self.field, state, path);
        followed || inner
    }

    fn name(&self) -> &'static str {
        "TilolangDate"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(props: &[(&str, &str)]) -> UiNode {
        let mut node = UiNode {
            key: "n".to_owned(),
            kind: "text".to_owned(),
            props: std::collections::BTreeMap::new(),
            binding: None,
            events: std::collections::BTreeMap::new(),
            anchor: None,
            children: Vec::new(),
        };
        for (name, value) in props {
            node.props.insert((*name).to_owned(), Value::text(*value));
        }
        node
    }

    /// A wall time a calendar keeps reads as the person reads a clock: its day and time of day,
    /// and a time at midnight as the day alone, never as its ISO words.
    #[test]
    fn a_wall_time_reads_as_its_day_and_time_and_a_midnight_as_its_day() {
        let yesterday = tilo_ui_base::clock::today() - jiff::Span::new().days(1);
        let local = format!("{yesterday}T15:00:00");
        let after = node(&[("value", &local), ("value:as", "time")]);
        let fact = tilo_ui_base::format::span(&local);
        assert_eq!(shown(&after, "value").as_deref(), Some(fact.as_str()));
        assert_eq!(
            shown_brief(&after, "value", None).as_deref(),
            Some(fact.as_str())
        );
        let local = format!("{yesterday}T00:00:00");
        let midnight = node(&[("value", &local), ("value:as", "time")]);
        let day = tilo_ui_base::format::day_done_today(yesterday);
        assert_eq!(shown(&midnight, "value").as_deref(), Some(day.as_str()));
        assert_eq!(
            shown_brief(&midnight, "value", None).as_deref(),
            Some(day.as_str())
        );
        let iso = node(&[("value", "2026-07-01T00:00:00")]);
        assert_eq!(
            shown(&iso, "value").as_deref(),
            Some("2026-07-01T00:00:00"),
            "text that says it is no time reads as the text it is"
        );
    }

    #[test]
    fn a_date_reads_in_the_persons_format_and_other_text_as_it_is() {
        let day = node(&[("value", "2026-10-24"), ("value:as", "date")]);
        assert_eq!(
            shown(&day, "value").as_deref(),
            Some(tilo_ui_base::format::date(Date::new(2026, 10, 24).unwrap()).as_str())
        );
        let none = node(&[("value", ""), ("value:as", "date")]);
        assert_eq!(shown(&none, "value").as_deref(), Some(""));
        let plain = node(&[("value", "2026-10-24")]);
        assert_eq!(shown(&plain, "value").as_deref(), Some("2026-10-24"));
    }

    #[test]
    fn a_picked_day_is_reported_as_iso_text() {
        let value = LocalState::new(String::new());
        let sink: EventSink = std::rc::Rc::default();
        let mut control = DateControl::new("due", &value, &sink, true);
        value.set("2026-11-02".to_owned());
        assert!(control.follow_value());
        assert_eq!(control.field.value(), Date::new(2026, 11, 2).ok());
        assert!(sink.is_empty(), "showing a value reports no edit");
    }

    fn at(hour: i8) -> String {
        let at = tilo_ui_base::clock::instant_of(jiff::civil::date(2026, 6, 30).at(hour, 0, 0, 0))
            .expect("nine in the morning exists");
        format!("{at:.0}")
    }

    #[test]
    fn file_rows_show_a_short_modification_time_and_details_keep_the_clock() {
        let yesterday = tilo_ui_base::clock::today() - jiff::Span::new().days(1);
        let changed =
            tilo_ui_base::clock::instant_of(yesterday.at(9, 0, 0, 0)).expect("local morning");
        let entry = node(&[("meta", &format!("{changed:.0}")), ("meta:as", "time")]);
        assert_eq!(
            shown_brief(&entry, "meta", None),
            Some(tilo_ui_base::format::list_date(&changed))
        );
        assert_eq!(
            shown(&entry, "meta"),
            Some(tilo_ui_base::format::timestamp(&changed))
        );
        assert_eq!(shown_tone(&entry, "meta", None), None);
    }

    #[test]
    fn a_day_reads_as_briefly_as_a_list_states_it() {
        let today = tilo_ui_base::clock::today();
        let yesterday = today - jiff::Span::new().days(1);
        let day = yesterday.strftime("%Y-%m-%d").to_string();
        let row = node(&[("value", &day), ("value:as", "date")]);
        assert_eq!(
            shown_brief(&row, "value", None),
            Some(tilo_ui_base::format::day_fact_today(yesterday, None).text)
        );
        assert_eq!(shown_tone(&row, "value", None), Some(Tone::Danger));

        let today_node = node(&[("value", &today.to_string()), ("value:as", "date")]);
        assert_eq!(
            shown_tone(&today_node, "value", None),
            None,
            "today is not late"
        );
    }

    #[test]
    fn a_done_day_reads_as_the_day_it_happened_and_is_never_overdue() {
        let today = tilo_ui_base::clock::today();
        let done = today - jiff::Span::new().days(40);
        let day = done.strftime("%Y-%m-%d").to_string();
        let mut row = node(&[("group", &day), ("group:as", "date")]);
        row.props.insert("group_done".to_owned(), Value::Int(1));
        assert_eq!(
            shown_brief(&row, "group", None),
            Some(tilo_ui_base::format::day_done_today(done)),
            "a heading over finished work says the day it happened"
        );
        assert_eq!(
            shown_tone(&row, "group", None),
            None,
            "what was finished is history, not late"
        );
    }

    #[test]
    fn a_list_heading_signals_an_overdue_day_unless_completed_or_styled() {
        use crate::adapter::{NodeSource, description_of};
        use tilo_ui_base::component::{Source, Value as Prop};

        let day = (tilo_ui_base::clock::today() - jiff::Span::new().days(1)).to_string();
        let mut item = row("ListItem", &[("group", &day), ("group:as", "date")]);
        let tone = |node: &UiNode| {
            let mut reconciler = crate::reconcile::Reconciler::new(std::rc::Rc::default());
            let description = description_of(node).expect("the list item is registered");
            NodeSource::props_of(node, description, &mut reconciler, None).prop("group_tone")
        };
        assert!(matches!(tone(&item), Some(Prop::Choice(name)) if name == "danger"));
        item.props.insert("group_done".to_owned(), Value::Int(1));
        assert!(tone(&item).is_none());
        item.props.remove("group_done");
        item.props
            .insert("group_tone".to_owned(), Value::text("neutral"));
        assert!(matches!(tone(&item), Some(Prop::Choice(name)) if name == "neutral"));
    }

    fn row(kind: &str, props: &[(&str, &str)]) -> UiNode {
        let mut row = node(props);
        row.kind = crate::adapter::kind(kind);
        row
    }

    fn row_facts(widget: &dyn tilo_ui_base::widget::Widget, found: &mut Option<String>) {
        if let Some(list_row) = widget
            .as_any()
            .and_then(|any| any.downcast_ref::<ui::widget::ListRow>())
        {
            *found = list_row.accessibility().and_then(|access| access.value);
            return;
        }
        for child in widget.children() {
            row_facts(child, found);
        }
    }

    fn heading(day: Date) -> String {
        tilo_ui_base::format::day_fact_today(day, None).text
    }

    #[test]
    fn a_day_fact_a_heading_over_the_row_says_is_the_headings_to_say() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let fact = row("ListRow", &[("meta", &day), ("meta:as", "date")]);
        assert_eq!(
            shown_brief(&fact, "meta", Some(&heading(today))),
            None,
            "the heading says the day: the row says nothing of its own"
        );
        assert_eq!(
            shown_brief(&fact, "meta", None),
            Some(heading(today)),
            "under no heading the row says the day"
        );
        assert_eq!(
            shown_brief(
                &fact,
                "meta",
                Some(&heading(today + jiff::Span::new().days(1)))
            ),
            Some(heading(today)),
            "a heading naming another day leaves the row its own"
        );
        assert_eq!(
            shown_tone(&fact, "meta", Some(&heading(today))),
            None,
            "a day the heading says is no fact of the row's, and reads in no tone"
        );
    }

    #[test]
    fn a_row_under_its_day_keeps_the_time_of_day_it_is_due() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let at_nine = Time::new(9, 0, 0, 0).expect("nine");
        let timed = row(
            "ListRow",
            &[("meta", &day), ("meta:as", "date"), ("meta:time", &at(9))],
        );
        assert_eq!(
            shown_brief(&timed, "meta", Some(&heading(today))).as_deref(),
            Some(tilo_ui_base::format::time(at_nine).as_str()),
            "the day is the heading's, and the time of day is the row's"
        );
        assert_eq!(
            shown_brief(&timed, "meta", None).as_deref(),
            Some(
                tilo_ui_base::format::day_fact_today(today, Some(at_nine))
                    .text
                    .as_str()
            ),
            "under no heading the day and its time read as one fact"
        );
    }

    #[test]
    fn the_tree_drops_a_rows_day_fact_a_heading_over_it_says() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let later = (today + jiff::Span::new().days(2))
            .strftime("%Y-%m-%d")
            .to_string();
        let mut card = row("Card", &[("title", &heading(today))]);
        card.children.push(row(
            "ListRow",
            &[
                ("title", "Water the plants"),
                ("meta", &day),
                ("meta:as", "date"),
            ],
        ));
        card.children.push(row(
            "ListRow",
            &[
                ("title", "Book the ferry"),
                ("meta", &later),
                ("meta:as", "date"),
            ],
        ));
        let shown = under_headings(card);
        assert!(
            !shown.children[0].props.contains_key("meta"),
            "the card says the day: the row says it no more"
        );
        assert_eq!(
            shown.children[1].props.get("meta"),
            Some(&Value::text(&later)),
            "a row due another day keeps its own"
        );
        assert_eq!(
            shown_brief(&shown.children[1], "meta", Some(&heading(today))),
            Some(heading(today + jiff::Span::new().days(2))),
            "and reads as that day under the card"
        );
    }

    fn card_row_facts(title: &str, meta: &[(&str, &str)]) -> Option<String> {
        let mut props = vec![("title", "Water the plants")];
        props.extend_from_slice(meta);
        let mut list = UiNode::empty("list", "card~rows");
        list.children.push(row("ListRow", &props));
        let mut card = row("Card", &[("title", title)]);
        card.children.push(list);
        let mut reconciler = crate::reconcile::Reconciler::new(std::rc::Rc::default());
        let element = reconciler.build(&crate::reconcile::normalize(&card));
        let mut found = None;
        row_facts(element.as_ref(), &mut found);
        found
    }

    #[test]
    fn a_card_naming_the_day_shows_no_day_on_its_rows() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let at_nine = Time::new(9, 0, 0, 0).expect("nine");
        assert_eq!(
            card_row_facts(
                &heading(today),
                &[("meta", &day), ("meta:as", "date"), ("meta:time", &at(9))]
            )
            .as_deref(),
            Some(tilo_ui_base::format::time(at_nine).as_str()),
            "the card says the day, so its row keeps the time of day it is due"
        );
        assert_eq!(
            card_row_facts(&heading(today), &[("meta", &day), ("meta:as", "date")]),
            None,
            "a row with no time of day has nothing left to say under the card's day"
        );
        assert_eq!(
            card_row_facts(
                &heading(today + jiff::Span::new().days(2)),
                &[("meta", &day), ("meta:as", "date")]
            )
            .as_deref(),
            Some(heading(today).as_str()),
            "a card naming another day leaves the row its own"
        );
    }

    #[test]
    fn the_tree_drops_a_rows_day_fact_a_group_over_it_says() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let at_nine = Time::new(9, 0, 0, 0).expect("nine");
        let mut item = node(&[("group", &day), ("group:as", "date")]);
        item.kind = crate::adapter::kind("ListItem");
        item.children.push(row(
            "ListRow",
            &[
                ("title", "Water the plants"),
                ("meta", &day),
                ("meta:as", "date"),
                ("meta:time", &at(9)),
            ],
        ));
        let shown = under_headings(item.clone());
        assert_eq!(
            shown.children[0].props.get("meta"),
            Some(&Value::text(tilo_ui_base::format::time(at_nine))),
            "the group says the day: the row keeps the time of day it is due"
        );

        // A group of finished work heads the day a row was done on, never the day it is due.
        item.props.insert("group_done".to_owned(), Value::Int(1));
        let done = under_headings(item);
        assert_eq!(
            done.children[0].props.get("meta"),
            Some(&Value::text(&day)),
            "a day finished on is no day a row is due by"
        );
    }

    #[test]
    fn a_day_and_the_time_it_is_due_read_as_one_fact() {
        let today = tilo_ui_base::clock::today();
        let day = today.strftime("%Y-%m-%d").to_string();
        let time = Time::new(9, 0, 0, 0).expect("nine");
        let alone = node(&[("value", &day), ("value:as", "date")]);
        let paired = node(&[
            ("value", &day),
            ("value:as", "date"),
            ("value:time", &at(9)),
        ]);
        assert_eq!(
            shown_brief(&paired, "value", None),
            Some(tilo_ui_base::format::day_fact_today(today, Some(time)).text)
        );
        assert_ne!(
            shown_brief(&paired, "value", None),
            shown_brief(&alone, "value", None),
            "the time of the day is part of the fact"
        );
        assert_eq!(
            shown(&paired, "value"),
            Some(tilo_ui_base::format::timestamp(&today.to_datetime(time))),
            "a form states the day and its time together"
        );
        assert_eq!(
            shown_tone(&paired, "value", None),
            None,
            "a day still to come is on time"
        );
    }
}
