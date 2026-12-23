//! Co-located Web (semantic HTML) renderers for all 14 described components in
//! `tilo-ui-input-widgets`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::{
    ClockProps, ColorPicker, ColorPickerProps, Countdown, CountdownProps, EnumField,
    EnumFieldProps, Link, LinkProps, Money, MoneyProps, NumberInput, NumberInputProps, PersonField,
    PersonFieldProps, PictureChoice, PictureChoiceProps, RadioGroup, RadioGroupProps, RelativeTime,
    ShortcutRecorder, ShortcutRecorderProps, TimeField, TimeFieldProps, TimeProps, Timer,
    TimerProps, WallClock,
};

impl WebRender for WallClock {
    fn render_web(props: ClockProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let sec = if props.secondary { " secondary" } else { "" };
        let zone = props.zone.as_deref().unwrap_or("Local");
        let _ = write!(
            out,
            "<span class=\"w-clock numeric{sec}\" data-zone=\"{}\"",
            escape(zone)
        );
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            "><time class=\"w-clock-time\">--:--</time>{}</span>",
            if props.facts {
                format!("<span class=\"w-clock-zone\">{}</span>", escape(zone))
            } else {
                String::new()
            }
        );
    }
}

impl WebRender for ColorPicker {
    fn render_web(props: ColorPickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let current = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        out.push_str("<div class=\"w-color-picker\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for swatch in &props.swatches {
            let active = if swatch.eq_ignore_ascii_case(&current) {
                " selected"
            } else {
                ""
            };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-swatch{active}\" style=\"background:{}\" \
                 aria-label=\"{}\" data-a=\"edit\" data-k=\"{}\" data-val=\"{}\"></button>",
                escape(swatch),
                escape(swatch),
                escape(ctx.key()),
                escape(swatch)
            );
        }
        let _ = write!(
            out,
            "<input type=\"color\" class=\"w-color-input\" value=\"{}\" data-a=\"edit\"",
            escape(if current.starts_with('#') {
                &current
            } else {
                "#4c6ef5"
            }),
        );
        ctx.write_key_attr(out);
        if let Some(label) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(label));
        }
        out.push('>');
        if let Some(color) = tilo_ui::color::parse_hex(current.trim())
            && let Some(label) = crate::color_picker::contrast_label(
                color,
                props
                    .contrast_with
                    .as_deref()
                    .and_then(|hex| tilo_ui::color::parse_hex(hex.trim())),
            )
        {
            let _ = write!(
                out,
                "<output aria-live=\"polite\">{}</output>",
                escape(&label)
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for Countdown {
    fn render_web(props: CountdownProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or("");
        let total = props.total.unwrap_or(0.0).max(0.0);
        let reading = crate::countdown::reading(
            props.at.0,
            props.total,
            tilo_process_services::time::unix_now_i64(),
        );
        let formatted = tilo_ui_base::format::timecode(reading.secs);
        let (dim, stroke) = props.size.unwrap_or_default().web_dimensions();
        let center = dim / 2.0;
        let radius = (dim - stroke) / 2.0;
        let _ = write!(
            out,
            "<div class=\"w-countdown\" role=\"timer\" data-at=\"{}\" data-total=\"{total:.1}\"",
            props.at.0
        );
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(fraction) = reading.fraction {
            let offset = 100.0 * (1.0 - fraction);
            let opacity = u8::from(fraction > 0.0);
            let _ = write!(
                out,
                "<svg class=\"w-countdown-ring\" viewBox=\"0 0 {dim} {dim}\" width=\"{dim}\" height=\"{dim}\" aria-hidden=\"true\">\
                 <circle cx=\"{center}\" cy=\"{center}\" r=\"{radius}\" fill=\"none\" stroke=\"var(--tilo-value-track)\" stroke-width=\"{stroke}\"/>\
                 <circle cx=\"{center}\" cy=\"{center}\" r=\"{radius}\" fill=\"none\" stroke=\"var(--tilo-value-fill)\" stroke-width=\"{stroke}\" \
                  pathLength=\"100\" stroke-opacity=\"{opacity}\" stroke-dasharray=\"100\" stroke-dashoffset=\"{offset:.2}\" stroke-linecap=\"round\" transform=\"rotate(-90 {center} {center})\"/>\
                 </svg>"
            );
        }
        let _ = write!(
            out,
            "<span class=\"w-countdown-value numeric\">{}</span>",
            escape(&formatted)
        );
        if !label.is_empty() {
            let _ = write!(out, "<span class=\"w-caption\">{}</span>", escape(label));
        }
        out.push_str("</div>");
    }
}

impl WebRender for EnumField {
    fn render_web(props: EnumFieldProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let current = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        out.push_str("<select class=\"w-select\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for opt in &props.cases {
            let sel = if opt.name == current { " selected" } else { "" };
            let label = if opt.label.is_empty() {
                opt.name.as_str()
            } else {
                opt.label.as_str()
            };
            let _ = write!(
                out,
                "<option value=\"{}\"{sel}>{}</option>",
                escape(&opt.name),
                escape(label)
            );
        }
        out.push_str("</select>");
    }
}

// A contact shortcut may name one recipient. Leave message contents,
// additional headers and service codes to the handler's own UI.
fn contact_destination(url: &str) -> bool {
    if let Some(address) = url.strip_prefix("mailto:") {
        return address.split_once('@').is_some_and(|(name, domain)| {
            !name.is_empty()
                && !domain.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~+!".contains(&b))
                && domain
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
        });
    }
    url.strip_prefix("tel:")
        .or_else(|| url.strip_prefix("sms:"))
        .is_some_and(|number| {
            let number = number.strip_prefix('+').unwrap_or(number);
            number.bytes().any(|b| b.is_ascii_digit())
                && number
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"().-".contains(&b))
        })
}

impl WebRender for Link {
    fn render_web(props: LinkProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or(&props.url);
        // An app command owns the activation, including Enter and Space.
        // A simultaneous href would navigate away before the app replies.
        let command = ctx.has_event("activate");
        let tag = if command {
            out.push_str(r#"<button class="w-link" type="button""#);
            "button"
        } else if props.url.starts_with("https://") || props.url.starts_with("http://") {
            let _ = write!(
                out,
                r#"<a class="w-link" href="{}" target="_blank" rel="noopener noreferrer""#,
                escape(&props.url)
            );
            "a"
        } else if contact_destination(&props.url) {
            let _ = write!(out, r#"<a class="w-link" href="{}""#, escape(&props.url));
            "a"
        } else {
            out.push_str(r#"<span class="w-link""#);
            "span"
        };
        if command {
            ctx.write_event_attrs("activate", out);
        } else {
            ctx.write_key_attr(out);
        }
        if let Some(icon) = props.icon.filter(|_| tag != "span") {
            let _ = write!(
                out,
                " data-link-action>{}<span>{}</span></{tag}>",
                ctx.icon_svg(icon),
                escape(label)
            );
        } else {
            let _ = write!(out, ">{}</{tag}>", escape(label));
        }
    }
}

impl WebRender for Money {
    fn render_web(props: MoneyProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let sec = if props.secondary { " secondary" } else { "" };
        let whole = props.micros as f64 / 1_000_000.0;
        let _ = write!(out, "<span class=\"w-text numeric{sec}\"");
        ctx.write_key_attr(out);
        let _ = write!(out, ">${whole:.2}</span>");
    }
}

impl WebRender for NumberInput {
    fn render_web(props: NumberInputProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_float()
            .unwrap_or_else(|| props.value.state.get());
        let compact = if props.compact { " compact" } else { "" };
        let label_opt = props.label.as_deref().filter(|s| !s.is_empty());
        let has_lbl = if label_opt.is_some() {
            " has-label"
        } else {
            ""
        };
        let _ = write!(out, "<div class=\"w-number-wrap{compact}{has_lbl}\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(l) = label_opt {
            let _ = write!(out, "<span class=\"w-number-label\">{}</span>", escape(l));
        }
        out.push_str("<div class=\"w-number-field\"><input type=\"number\" class=\"w-input numeric\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{val}\"");
        if let Some(min) = props.min {
            let _ = write!(out, " min=\"{min}\"");
        }
        if let Some(max) = props.max {
            let _ = write!(out, " max=\"{max}\"");
        }
        if let Some(step) = props.step {
            let _ = write!(out, " step=\"{step}\"");
        }
        if let Some(l) = label_opt {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        if !props.enabled {
            out.push_str(" disabled");
        }
        out.push('>');
        if let Some(sfx) = props.suffix.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<span class=\"w-input-suffix\">{}</span>", escape(sfx));
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for PersonField {
    fn render_web(props: PersonFieldProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let current = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        out.push_str("<select class=\"w-select\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        out.push_str(" aria-label=\"Person\">");
        person_options(&props, &current, out);
        out.push_str("</select>");
    }
}

fn person_options(props: &PersonFieldProps, current: &str, out: &mut String) {
    let none = tilo_ui_base::i18n::widget_format("person-field-none", &[]);
    let _ = write!(out, r#"<option value="">{}</option>"#, escape(&none));
    if let Some(people) = props.people.as_ref() {
        for person in people {
            let id = person.identity.to_string();
            let sel = if id == current { " selected" } else { "" };
            let _ = write!(
                out,
                "<option value=\"{}\"{sel}>{}</option>",
                escape(&id),
                escape(&person.name)
            );
        }
    }
}

#[test]
fn the_empty_person_option_follows_the_language_and_still_clears() {
    use tilo_ui_base::i18n::I18nManager;
    I18nManager::install("en-US", "en-US", &[("en-US", ""), ("de-DE", "")]).unwrap();
    let props = PersonFieldProps::default();
    for (locale, label) in [
        ("en-US", "No one"),
        ("de-DE", "Niemand"),
        ("en-US", "No one"),
    ] {
        I18nManager::set_locale(locale);
        let mut html = String::new();
        person_options(&props, "", &mut html);
        assert_eq!(html, format!(r#"<option value="">{label}</option>"#));
    }
}

impl WebRender for PictureChoice {
    fn render_web(props: PictureChoiceProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-picture-choice\" role=\"radiogroup\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for (i, opt) in props.options.iter().enumerate() {
            let sel = props.selected == i64::try_from(i).ok();
            let cls = if sel {
                "w-pic-opt selected"
            } else {
                "w-pic-opt"
            };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"{cls}\" role=\"radio\" aria-checked=\"{sel}\" \
                 data-a=\"fire\" data-ev=\"change\" data-k=\"{}\" data-val=\"{i}\">{}</button>",
                escape(ctx.key()),
                escape(&opt.label)
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for RadioGroup {
    fn render_web(props: RadioGroupProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-radio-group\" role=\"radiogroup\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for (i, opt) in props.options.iter().enumerate() {
            let checked = props.selected == i64::try_from(i).ok();
            let _ = write!(
                out,
                "<label class=\"w-radio\"><input type=\"radio\" name=\"rg-{}\" value=\"{i}\" \
                 data-a=\"fire\" data-ev=\"change\" data-k=\"{}\"",
                escape(ctx.key()),
                escape(ctx.key())
            );
            if checked {
                out.push_str(" checked");
            }
            if !props.enabled {
                out.push_str(" disabled");
            }
            let _ = write!(out, "><span>{}</span></label>", escape(&opt.label));
        }
        out.push_str("</div>");
    }
}

impl WebRender for RelativeTime {
    fn render_web(props: TimeProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let sec = if props.secondary { " secondary" } else { "" };
        let role_cls = match props.role {
            tilo_ui_base::tokens::TextRole::Display => " role-display",
            tilo_ui_base::tokens::TextRole::Title => " role-title",
            tilo_ui_base::tokens::TextRole::Heading => " role-heading",
            tilo_ui_base::tokens::TextRole::Subheading => " role-subheading",
            tilo_ui_base::tokens::TextRole::Caption => " role-caption",
            tilo_ui_base::tokens::TextRole::Code => " role-code",
            _ => "",
        };
        let ts = props.at.0;
        let now = tilo_process_services::time::unix_now_ms_i64() / 1000;
        let shown = if props.clock {
            crate::relative_time::clock_text(ts)
        } else {
            let effective = if props.past && ts > now { now } else { ts };
            crate::relative_time::relative_text(effective, now)
        };
        let display = if shown.is_empty() {
            ts.to_string()
        } else {
            shown
        };
        let _ = write!(out, "<time class=\"w-text numeric{role_cls}{sec}\"");
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            " datetime=\"{ts}\">{}{}</time>",
            escape(&props.lead),
            escape(&display)
        );
    }
}

impl WebRender for ShortcutRecorder {
    fn render_web(props: ShortcutRecorderProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let display = if val.is_empty() {
            props.default.as_deref().unwrap_or("Record shortcut")
        } else {
            val.as_str()
        };
        let _ = write!(
            out,
            "<kbd class=\"w-kbd w-shortcut\" tabindex=\"0\" data-k=\"{}\">{}</kbd>",
            escape(ctx.key()),
            escape(display)
        );
    }
}

impl WebRender for TimeField {
    fn render_web(props: TimeFieldProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let time = tilo_ui::widget::date_field::time_in(Some(&val));
        let shown = tilo_ui::widget::date_field::with_time("", time);
        let name = tilo_ui_base::i18n::widget_format("time-field-name", &[]);
        out.push_str(r#"<input type="time" class="w-input" data-a="edit""#);
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            r#" aria-label="{}" value="{}">"#,
            escape(&name),
            escape(&shown)
        );
    }
}

impl WebRender for Timer {
    fn render_web(props: TimerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        // Keep the deadline in the window, across redraws of the same key.
        let _ = write!(
            out,
            r#"<span hidden data-timer data-after="{}" data-every="{}" data-restart="{}""#,
            props.after,
            props.every,
            escape(&props.restart)
        );
        ctx.write_key_attr(out);
        out.push_str("></span>");
    }
}
