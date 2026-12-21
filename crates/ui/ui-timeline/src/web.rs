//! Co-located Web (semantic HTML + SVG) renderers for [`Timeline`] and [`TrackTimeline`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::timeline::{
    MINUTES_PER_DAY, TimelineItemProps, hour_label, local_day_minute, minute_text, period_days,
    splits_for,
};
use crate::{
    Timeline, TimelineMode, TimelineProps, TimelineTone, TrackTimeline, TrackTimelineProps,
};

fn tone_class(tone: TimelineTone) -> &'static str {
    match tone {
        TimelineTone::First | TimelineTone::Fourth | TimelineTone::Eighth => "tone-accent",
        TimelineTone::Second => "tone-warning",
        TimelineTone::Third => "tone-success",
        TimelineTone::Sixth => "tone-danger",
        TimelineTone::Fifth | TimelineTone::Seventh => "tone-info",
        TimelineTone::Neutral => "tone-neutral",
    }
}

fn format_tc(secs: f64) -> String {
    tilo_ui_base::format::timecode(secs.max(0.0).round() as u64)
}

/// The open_day handler accepts a Time. Local noon is on the requested
/// date even where a summer-time change skips midnight.
fn day_action(day: jiff::civil::Date, attrs: &str) -> Option<String> {
    if attrs.is_empty() {
        return None;
    }
    let at = tilo_ui_base::clock::instant_of(day.at(12, 0, 0, 0))?;
    Some(format!(r#" type="button"{attrs} data-val="{at}""#))
}

fn render_month(props: &TimelineProps, attrs: &str, out: &mut String) {
    out.push_str("<div class=\"w-timeline-month\">");
    for day in tilo_ui_base::format::week() {
        let label = tilo_ui_base::format::weekday_short(day);
        let _ = write!(
            out,
            "<div class=\"w-timeline-dow\">{}</div>",
            escape(&label)
        );
    }
    let (anchor, _) = crate::timeline::local_day_minute(props.start);
    let today = tilo_ui_base::clock::today();
    let grid = crate::timeline::month_grid(anchor);
    let events = columns(&props.items, &grid);
    for (day, mut column) in grid.into_iter().zip(events) {
        column.all_day.sort_by(|a, b| a.key.cmp(&b.key));
        let outside = if day.month() == anchor.month() {
            ""
        } else {
            " outside"
        };
        let selected = if day == anchor { " selected" } else { "" };
        let current = if day == today {
            " aria-current=\"date\""
        } else {
            ""
        };
        let _ = write!(out, r#"<div class="w-timeline-cell{outside}{selected}">"#);
        let action = day_action(day, attrs);
        if let Some(button) = &action {
            let _ = write!(
                out,
                r#"<button class="w-month-date"{button} aria-label="{}">"#,
                escape(&tilo_ui_base::format::day_heading_short(day))
            );
        }
        let _ = write!(
            out,
            r#"<time datetime="{day}" class="w-timeline-daynum"{current}>{}</time>"#,
            day.day()
        );
        if action.is_some() {
            out.push_str("</button>");
        }
        let all_day = column.all_day.into_iter().map(|item| (item, None));
        let timed = column
            .timed
            .into_iter()
            .map(|slot| (slot.item, Some(minute_text(slot.start))));
        for (item, time) in all_day.chain(timed) {
            let title = item.title.as_deref().unwrap_or("Event");
            let label = time
                .as_ref()
                .map_or_else(|| title.to_owned(), |at| format!("{at} {title}"));
            let tone = tone_class(item.tone);
            let _ = write!(
                out,
                r#"<button type="button" class="w-timeline-chip {tone}" data-a="fire" data-ev="pressed" data-k="{}" aria-label="{label}" title="{label}"><span>{}</span>"#,
                escape(&item.key),
                escape(title),
                label = escape(&label),
            );
            if let Some(at) = time {
                let _ = write!(out, "<span>{}</span>", escape(&at));
            }
            out.push_str("</button>");
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
}

struct Slot<'a> {
    item: &'a TimelineItemProps,
    start: i64,
    end: i64,
}

#[derive(Default)]
struct Column<'a> {
    all_day: Vec<&'a TimelineItemProps>,
    timed: Vec<Slot<'a>>,
}

/// Split at local midnights. A timed meeting ending at midnight belongs
/// entirely to the previous day. All-day ranges include their last date.
fn columns<'a>(items: &'a [TimelineItemProps], days: &[jiff::civil::Date]) -> Vec<Column<'a>> {
    let mut cols: Vec<Column<'_>> = days.iter().map(|_| Column::default()).collect();
    for item in items {
        let (first, start) = local_day_minute(item.start);
        let (last, end) = item.end.map_or((first, MINUTES_PER_DAY), local_day_minute);
        // Only visit the visible dates this event touches, even in a six-week month.
        let index = days.partition_point(|day| *day < first);
        for (&day, col) in days[index..].iter().zip(&mut cols[index..]) {
            if day > last {
                break;
            }
            if item.all_day {
                col.all_day.push(item);
            } else if day == first || day != last || end > 0 {
                let from = if day == first { start } else { 0 };
                let to = if day == last { end } else { MINUTES_PER_DAY };
                col.timed.push(Slot {
                    item,
                    start: from,
                    end: if to <= from {
                        (from + 15).min(MINUTES_PER_DAY)
                    } else {
                        to
                    },
                });
            }
        }
    }
    for col in &mut cols {
        col.timed.sort_by_key(|s| (s.start, -s.end));
    }
    cols
}

fn render_slots(slots: &[Slot<'_>], hour: f64, out: &mut String) {
    // Keep a short meeting legible without covering the next meeting's button.
    let min_minutes = (24.0 * 60.0 / hour).ceil() as i64;
    let intervals: Vec<_> = slots
        .iter()
        .map(|s| {
            let start = s.start.min(MINUTES_PER_DAY - min_minutes);
            (start, s.end.max(start + min_minutes))
        })
        .collect();
    let stacks: Vec<_> = slots.iter().map(|s| s.item.stack).collect();
    for ((slot, (start, end)), split) in slots
        .iter()
        .zip(&intervals)
        .zip(splits_for(&intervals, &stacks))
    {
        let item = slot.item;
        let title = item.title.as_deref().unwrap_or_default();
        let at = minute_text(slot.start);
        let location = item.location.as_deref().filter(|s| !s.is_empty());
        let mut label = format!("{title} · {at}");
        if let Some(place) = location {
            let _ = write!(label, " · {place}");
        }
        let height = (end - start) as f64 * hour / 60.0;
        let top = *start as f64 * hour / 60.0;
        let tone = tone_class(item.tone);
        let _ = write!(
            out,
            r#"<button type="button" class="w-timeline-block {tone}" data-a="fire" data-ev="pressed" data-k="{}" style="top:{top:.2}px;height:{height:.2}px;--lane:{};--lanes:{}" title="{label}" aria-label="{label}"><span class="w-timeline-title">{}</span>"#,
            escape(&item.key),
            split.index,
            split.of,
            escape(title),
            label = escape(&label)
        );
        if height >= 40.0 {
            let _ = write!(
                out,
                r#"<span class="w-timeline-time">{}</span>"#,
                escape(&at)
            );
        }
        if height >= 58.0
            && let Some(place) = location
        {
            let _ = write!(
                out,
                r#"<span class="w-timeline-loc">{}</span>"#,
                escape(place)
            );
        }
        out.push_str("</button>");
    }
}

fn render_hours(props: &TimelineProps, attrs: &str, out: &mut String) {
    let (anchor, _) = local_day_minute(props.start);
    let days = period_days(props.range, anchor);
    let cols = columns(&props.items, &days);
    let hour = (64.0 * props.zoom.clamp(1.0, 2.5)).round();
    let first = cols
        .iter()
        .filter_map(|col| col.timed.first())
        .map(|s| s.start)
        .min()
        .unwrap_or(9 * 60);
    let offset = (first / 60 - 1).max(0) as f64 * hour;
    let _ = write!(
        out,
        r#"<div class="w-timeline-grid" style="--hour-h:{hour}px;--days:{}" data-offset="{offset}" data-period="{}""#,
        days.len(),
        days[0]
    );
    if props.show_now {
        let zone = tilo_ui_base::clock::Zone::here().name().unwrap_or_default();
        let _ = write!(out, r#" data-now-zone="{}""#, escape(&zone));
    }
    out.push_str(r#"><div class="w-timeline-head"><div class="w-timeline-corner"></div>"#);
    for (day, col) in days.iter().zip(&cols) {
        let _ = write!(out, r#"<div class="w-timeline-heading" data-day="{day}">"#);
        let action = day_action(*day, attrs);
        let tag = if action.is_some() { "button" } else { "div" };
        let button = action.as_deref().unwrap_or_default();
        let weekday = tilo_ui_base::format::weekday_short(day.weekday());
        let _ = write!(
            out,
            r#"<{tag} class="w-timeline-date"{button} aria-label="{}"><span>{}</span><time datetime="{day}">{}</time></{tag}>"#,
            escape(&tilo_ui_base::format::day_heading_short(*day)),
            escape(&weekday),
            day.day()
        );
        for item in &col.all_day {
            let tone = tone_class(item.tone);
            let title = escape(item.title.as_deref().unwrap_or_default());
            let _ = write!(
                out,
                r#"<button type="button" class="w-timeline-chip {tone}" data-a="fire" data-ev="pressed" data-k="{}" title="{title}">{title}</button>"#,
                escape(&item.key)
            );
        }
        out.push_str("</div>");
    }
    out.push_str(
        r#"</div><div class="w-timeline-body"><div class="w-timeline-hours" aria-hidden="true">"#,
    );
    for h in 0..24 {
        let _ = write!(
            out,
            r#"<div class="w-timeline-hour">{}</div>"#,
            escape(&hour_label(h))
        );
    }
    out.push_str("</div>");
    for (day, col) in days.iter().zip(&cols) {
        let _ = write!(out, r#"<div class="w-timeline-col" data-day="{day}">"#);
        render_slots(&col.timed, hour, out);
        if props.show_now {
            out.push_str(r#"<div class="w-timeline-now" aria-hidden="true" hidden></div>"#);
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div>");
}

impl WebRender for Timeline {
    fn render_web(props: TimelineProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let mode_str = match props.range {
            TimelineMode::Day => "day",
            TimelineMode::Week => "week",
            TimelineMode::Month => "month",
        };
        let _ = write!(
            out,
            "<div class=\"w-timeline mode-{mode_str}\" data-start=\"{}\" data-zoom=\"{:.2}\"",
            props.start.0,
            props.zoom.max(0.5)
        );
        ctx.write_key_attr(out);
        if let Some(label) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(label));
        }
        out.push('>');

        let mut attrs = String::new();
        ctx.write_event_attrs("open_day", &mut attrs);
        if props.range == TimelineMode::Month {
            render_month(&props, &attrs, out);
        } else {
            render_hours(&props, &attrs, out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for TrackTimeline {
    fn render_web(props: TrackTimelineProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let total = props.length.max(props.span).max(1.0);
        let play_pct = (props.playhead / total * 100.0).clamp(0.0, 100.0);
        out.push_str("<div class=\"w-track-timeline\"");
        ctx.write_key_attr(out);
        if let Some(label) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(label));
        }
        out.push('>');

        // Timecode ruler with ticks + playhead + clip warning flags
        out.push_str("<div class=\"w-track-ruler\">");
        let ticks = 8;
        for i in 0..=ticks {
            let pct = (f64::from(i) / f64::from(ticks)) * 100.0;
            let tc = format_tc(total * (f64::from(i) / f64::from(ticks)));
            let _ = write!(
                out,
                "<span class=\"w-track-tick\" style=\"left:{pct:.1}%\">{tc}</span>"
            );
        }
        for &clip_t in &props.clips {
            let cp = (clip_t / total * 100.0).clamp(0.0, 100.0);
            let _ = write!(
                out,
                "<span class=\"w-track-clip-flag\" style=\"left:{cp:.2}%\" title=\"Audio clip at {}\"></span>",
                format_tc(clip_t)
            );
        }
        let _ = write!(
            out,
            "<div class=\"w-track-playhead\" style=\"left:{play_pct:.2}%\" title=\"Playhead {}\"></div></div>",
            format_tc(props.playhead)
        );

        for track in &props.tracks {
            let label = track.label.as_deref().unwrap_or("Track");
            let muted = if track.muted { " muted" } else { "" };
            let _ = write!(
                out,
                "<div class=\"w-track-row{muted}\"><div class=\"w-track-label\">{}</div><div class=\"w-track-lane\">",
                escape(label)
            );
            for span in &track.spans {
                let left = (span.start / total * 100.0).clamp(0.0, 100.0);
                let width = (span.length.max(0.1) / total * 100.0).clamp(1.5, 100.0 - left);
                let span_label = span.label.as_deref().unwrap_or("");
                let _ = write!(
                    out,
                    "<div class=\"w-track-span\" style=\"left:{left:.2}%;width:{width:.2}%\" title=\"{} ({})\">{}</div>",
                    escape(span_label),
                    format_tc(span.length),
                    escape(span_label)
                );
            }
            let _ = write!(
                out,
                "<div class=\"w-track-playhead-line\" style=\"left:{play_pct:.2}%\"></div></div></div>"
            );
        }
        out.push_str("</div>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::component::Moment;

    #[test]
    fn local_midnight_ends_a_meeting_and_splits_one_that_continues() {
        let days = [
            jiff::civil::date(2026, 3, 18),
            jiff::civil::date(2026, 3, 19),
        ];
        let moment = |i: usize, hour| {
            Moment(
                tilo_ui_base::clock::instant_of(days[i].at(hour, 0, 0, 0))
                    .unwrap()
                    .as_second(),
            )
        };
        let meeting = |end| TimelineItemProps {
            start: moment(0, 23),
            end: Some(moment(1, end)),
            ..Default::default()
        };
        let items = [
            TimelineItemProps {
                key: "ends".into(),
                ..meeting(0)
            },
            TimelineItemProps {
                key: "continues".into(),
                ..meeting(2)
            },
        ];
        let cols = columns(&items, &days);
        assert_eq!(cols[0].timed.len(), 2);
        assert_eq!(cols[1].timed.len(), 1);
        let next = &cols[1].timed[0];
        assert_eq!((next.start, next.end), (0, 120));
        let mut html = String::new();
        render_slots(&cols[0].timed, 64.0, &mut html);
        assert!(html.contains("--lane:0;--lanes:2"));
        assert!(html.contains("--lane:1;--lanes:2"));

        html.clear();
        let [ends, continues] = items;
        render_month(
            &TimelineProps {
                range: TimelineMode::Month,
                start: moment(0, 12),
                items: vec![
                    ends,
                    continues,
                    TimelineItemProps {
                        key: "all-day".into(),
                        all_day: true,
                        start: moment(0, 0),
                        end: Some(moment(1, 0)),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            "",
            &mut html,
        );
        let tomorrow = html.split_once("datetime=\"2026-03-19\"").unwrap().1;
        assert_eq!(html.matches(r#"data-k="ends""#).count(), 1);
        assert!(!tomorrow.contains(r#"data-k="ends""#));
        assert_eq!(html.matches(r#"data-k="all-day""#).count(), 2);
        assert_eq!(html.matches(r#"data-k="continues""#).count(), 2);
        assert!(tomorrow.contains(&format!("<span>{}</span>", minute_text(0))));
    }

    #[test]
    fn web_month_shows_the_whole_leap_month_and_keeps_an_event_on_its_date() {
        let at = Moment(
            "2024-02-15T12:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_second(),
        );
        let day = crate::timeline::local_day_minute(at).0;
        let mut html = String::new();
        render_month(
            &TimelineProps {
                range: TimelineMode::Month,
                start: at,
                items: vec![crate::TimelineItemProps {
                    start: at,
                    title: Some("Review <draft>".into()),
                    key: "meeting".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            "",
            &mut html,
        );
        assert!(html.contains("datetime=\"2024-02-01\""));
        assert!(html.contains("datetime=\"2024-02-29\""));
        assert!(!html.contains("2024-02-30"));
        let before = html.split("Review &lt;draft&gt;").next().unwrap();
        assert!(
            before
                .rsplit("<time ")
                .next()
                .unwrap()
                .contains(&day.to_string())
        );
        assert_eq!(html.matches("data-k=\"meeting\"").count(), 1);
        let label = html
            .split_once("aria-label=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(label.ends_with(" Review &lt;draft&gt;"));
        assert!(label.contains(&crate::timeline::minute_text(
            crate::timeline::local_day_minute(at).1
        )));
    }
}
