//! Co-located Web (semantic HTML + SVG) renderers for [`Timeline`] and [`TrackTimeline`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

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

fn format_hm(secs: i64) -> String {
    let day_secs = secs.rem_euclid(86_400);
    let h = (day_secs / 3600) as i8;
    let m = ((day_secs % 3600) / 60) as i8;
    tilo_ui_base::format::time(tilo_ui_base::format::Time::new(h, m, 0, 0).unwrap_or_default())
}

fn format_tc(secs: f64) -> String {
    tilo_ui_base::format::timecode(secs.max(0.0).round() as u64)
}

fn render_month(props: &TimelineProps, out: &mut String) {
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
    let mut events = vec![Vec::new(); grid.len()];
    for item in &props.items {
        let (start, minute) = crate::timeline::local_day_minute(item.start);
        let end = item
            .end
            .map_or(start, |at| crate::timeline::local_day_minute(at).0);
        let first = grid.partition_point(|day| *day < start);
        let after = grid.partition_point(|day| *day <= end);
        for bucket in &mut events[first..after.max(first)] {
            bucket.push((minute, item));
        }
    }
    for (day, mut bucket) in grid.into_iter().zip(events) {
        bucket.sort_by_key(|(minute, item)| (!item.all_day, *minute, &item.key));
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
        let _ = write!(
            out,
            "<div class=\"w-timeline-cell{outside}{selected}\"><time datetime=\"{day}\" class=\"w-timeline-daynum\"{current}>{}</time>",
            day.day()
        );
        for (minute, item) in bucket {
            let title = item.title.as_deref().unwrap_or("Event");
            let time = (!item.all_day).then(|| crate::timeline::minute_text(minute));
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

        // All-day strip
        let all_day_items: Vec<_> = props.items.iter().filter(|i| i.all_day).collect();
        if props.range != TimelineMode::Month && !all_day_items.is_empty() {
            out.push_str("<div class=\"w-timeline-allday\"><span class=\"w-timeline-gutter-lbl\">All day</span><div class=\"w-timeline-allday-lane\">");
            for item in all_day_items {
                let title = item.title.as_deref().unwrap_or("Untitled event");
                let tone = tone_class(item.tone);
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-timeline-chip {tone}\" data-a=\"fire\" data-ev=\"pressed\" data-k=\"{}\">{}</button>",
                    escape(&item.key),
                    escape(title)
                );
            }
            out.push_str("</div></div>");
        }

        let timed: Vec<_> = props.items.iter().filter(|i| !i.all_day).collect();
        match props.range {
            TimelineMode::Month => {
                render_month(&props, out);
            }
            TimelineMode::Day | TimelineMode::Week => {
                let cols = if matches!(props.range, TimelineMode::Week) {
                    7
                } else {
                    1
                };
                let day0 = props.start.0 - props.start.0.rem_euclid(86_400);
                let hour_px = (44.0 * props.zoom.clamp(0.7, 2.5)).round();
                let grid_h = hour_px * 16.0; // 06:00..22:00 primary window
                let _ = write!(
                    out,
                    "<div class=\"w-timeline-grid cols-{cols}\" style=\"--hour-h:{hour_px}px;min-height:{grid_h}px\">"
                );
                // Hour gutter (06:00 - 21:00)
                out.push_str("<div class=\"w-timeline-hours\" aria-hidden=\"true\">");
                for h in 6..22 {
                    let _ = write!(out, "<div class=\"w-timeline-hour\">{h:02}:00</div>");
                }
                out.push_str("</div>");

                // Day columns
                out.push_str("<div class=\"w-timeline-cols\">");
                for c in 0..cols {
                    let col_start = day0 + i64::from(c) * 86_400;
                    let col_end = col_start + 86_400;
                    out.push_str("<div class=\"w-timeline-col\">");
                    for item in &timed {
                        let in_col = if cols == 1 {
                            true
                        } else {
                            item.start.0 >= col_start && item.start.0 < col_end
                        };
                        if !in_col {
                            continue;
                        }
                        let start_sec = item.start.0.rem_euclid(86_400) as f64;
                        let end_sec = item
                            .end
                            .map(|e| e.0.rem_euclid(86_400) as f64)
                            .unwrap_or(start_sec + 3600.0)
                            .max(start_sec + 1800.0);
                        let top_pct =
                            (((start_sec / 3600.0) - 6.0) / 16.0 * 100.0).clamp(0.0, 94.0);
                        let height_pct = (((end_sec - start_sec) / 3600.0) / 16.0 * 100.0)
                            .clamp(4.0, 100.0 - top_pct);
                        let title = item.title.as_deref().unwrap_or("Untitled event");
                        let tone = tone_class(item.tone);
                        let time_str = format_hm(item.start.0);
                        let _ = write!(
                            out,
                            "<button type=\"button\" class=\"w-timeline-block {tone}\" \
                             style=\"top:{top_pct:.2}%;height:{height_pct:.2}%\" \
                             data-a=\"fire\" data-ev=\"pressed\" data-k=\"{}\">",
                            escape(&item.key)
                        );
                        let _ = write!(
                            out,
                            "<span class=\"w-timeline-time\">{time_str}</span>\
                             <span class=\"w-timeline-title\">{}</span>",
                            escape(title)
                        );
                        if let Some(loc) = item.location.as_deref().filter(|s| !s.is_empty()) {
                            let _ = write!(
                                out,
                                "<span class=\"w-timeline-loc\">{}</span>",
                                escape(loc)
                            );
                        }
                        out.push_str("</button>");
                    }
                    if props.show_now && c == 0 {
                        out.push_str("<div class=\"w-timeline-now\" style=\"top:38%\"></div>");
                    }
                    out.push_str("</div>");
                }
                out.push_str("</div></div>");
            }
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
