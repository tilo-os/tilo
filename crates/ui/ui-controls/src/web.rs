//! Co-located Web (semantic HTML/SVG) and Android (`PlatformNode` IR) renderers for every
//! described component in `tilo-ui-controls`.
//!
//! Auto-discovered by `tilo-component-scan` and wired onto `COMPONENTS` alongside Native
//! (`impl Described for W`), consuming the exact same typed `W::Props`.

use std::fmt::Write as _;

use tilo_ui_base::a11y::Politeness;
use tilo_ui_base::component::{
    AndroidRender, PlatformNode, PlatformProp, PlatformRenderCtx, WebRender, WebRenderCtx,
};
use tilo_ui_base::page_css::escape;
use tilo_ui_base::text_render::ParagraphAlign;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::Tone;

use crate::widget::{
    Autocomplete, AutocompleteProps, Badge, BadgeProps, BarGauge, BarGaugeProps, Button,
    ButtonProps, ButtonRole, Checkbox, CheckboxProps, Chip, ChipProps, CodeEditor, CodeEditorProps,
    ControlSize, InState, InStateProps, MenuButton, MenuButtonProps, ProgressBar, ProgressBarProps,
    ProgressRing, ProgressRingProps, ProgressRingSize, Spinner, SpinnerProps, Text, TextInput,
    TextInputProps, TextProps,
};

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Presence(_) => "tone-accent",
        Tone::Success => "tone-success",
        Tone::Warning => "tone-warning",
        Tone::Danger => "tone-danger",
        Tone::Info => "tone-info",
        Tone::Neutral => "tone-neutral",
    }
}

// Fill belongs to the parent layout, outside the typed control props.
fn fill_weight(ctx: &WebRenderCtx<'_>) -> Option<f64> {
    ctx.raw_prop_text("fill")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|weight| weight.is_finite() && *weight > 0.0)
}

/// The shared web class for a button, menu or popover trigger.
pub fn button_role_class(role: Option<ButtonRole>, icon_only: bool) -> &'static str {
    match role {
        Some(ButtonRole::Primary | ButtonRole::PrimaryKey) => "primary",
        Some(ButtonRole::Destructive) => "destructive",
        Some(ButtonRole::Plain | ButtonRole::Bar | ButtonRole::WindowLight) => "plain",
        Some(ButtonRole::Tile) => "plain tile",
        None if icon_only => "plain",
        Some(ButtonRole::Secondary | ButtonRole::Key | ButtonRole::OperatorKey) | None => {
            "secondary"
        }
    }
}

fn size_class(size: ControlSize) -> &'static str {
    match size {
        ControlSize::Small => " small",
        ControlSize::Large => " large",
        ControlSize::Regular => "",
    }
}

fn live_attr(live: Option<Politeness>, out: &mut String) {
    match live {
        Some(Politeness::Polite) => out.push_str(" aria-live=\"polite\""),
        Some(Politeness::Assertive) => out.push_str(" aria-live=\"assertive\""),
        None => {}
    }
}

fn render_faces(faces: &[tilo_ui_base::component::Person], out: &mut String) {
    if faces.is_empty() {
        return;
    }
    out.push_str("<span class=\"w-faces\">");
    for person in faces.iter().take(3) {
        let initial: String = person
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect();
        let _ = write!(
            out,
            "<span class=\"w-face\" title=\"{}\">{}</span>",
            escape(&person.name),
            escape(&initial.to_uppercase())
        );
    }
    if faces.len() > 3 {
        let _ = write!(out, "<span class=\"w-face\">+{}</span>", faces.len() - 3);
    }
    out.push_str("</span>");
}

// ── Button ──────────────────────────────────────────────────────────────────

/// The same activity mark on an icon and on the button it previews.
pub fn write_icon_badge(count: Option<i64>, dot: bool, alert: bool, out: &mut String) {
    if let Some(count) = count
        && count > 0
    {
        let badge_cls = if alert {
            "w-badge tone-warning"
        } else {
            "w-badge tone-accent"
        };
        let display = if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        };
        let _ = write!(out, "<span class=\"{badge_cls}\">{display}</span>");
    } else if dot {
        let dot_cls = if alert {
            "w-dot tone-warning"
        } else {
            "w-dot tone-accent"
        };
        let _ = write!(out, "<span class=\"{dot_cls}\"></span>");
    }
}

impl WebRender for Button {
    fn render_web(props: ButtonProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let role = match props.role {
            Some(ButtonRole::Key) => "key",
            Some(ButtonRole::OperatorKey) => "key operator",
            Some(ButtonRole::PrimaryKey) => "key primary",
            role => button_role_class(role, props.icon_only || !props.faces.is_empty()),
        };
        let size = size_class(props.size);
        let light = if props.role == Some(ButtonRole::WindowLight) && props.icon_only {
            use tilo_ui_base::icons::Icon;
            match props.icon {
                Some(Icon::X) => " window-light close",
                Some(Icon::Minus) => " window-light minimize",
                Some(Icon::Maximize2 | Icon::Minimize2) => " window-light zoom",
                _ => "",
            }
        } else {
            ""
        };
        let toggled = if props.toggled == Some(true) {
            " toggled"
        } else {
            ""
        };
        let icon_only_cls =
            if props.icon_only && props.icon.is_some() && props.additional_icons.is_empty() {
                " icon-only"
            } else {
                ""
            };
        let enabled = props.enabled && ctx.has_event("press");
        let disabled_attr = if enabled { "" } else { " disabled" };

        let _ = write!(
            out,
            "<button type=\"button\" class=\"w-btn {role}{size}{toggled}{icon_only_cls}{light}\"{disabled_attr}"
        );
        ctx.write_key_attr(out);
        // Style the symbol independently of the translated accessible name.
        if props.icon_only
            && let Some(icon) = props.icon
        {
            let _ = write!(out, " data-icon=\"{}\"", icon.name());
        }
        // Compare the live count even while both faces read 99+.
        if props.icon_only && matches!(props.role, Some(ButtonRole::Tile | ButtonRole::Plain)) {
            if props.alert {
                out.push_str(" data-attention");
            }
            if let Some(count) = props.count.filter(|count| *count > 0) {
                let _ = write!(out, " data-unread=\"{count}\"");
            } else if props.dot {
                out.push_str(if props.alert {
                    " data-unread=\"alert\""
                } else {
                    " data-unread=\"dot\""
                });
            }
        }
        // A labelled bar action uses the same provider mark as the model
        // picker. Share the style attribute with the layout's fill weight.
        let weight = fill_weight(ctx);
        let ink = if props.role == Some(ButtonRole::Bar) && !props.icon_only {
            props.icon.and_then(|icon| icon.provider_ink(ctx.theme()))
        } else {
            None
        };
        if let Some([r, g, b]) = ink {
            let _ = write!(out, r#" style="--provider-ink:rgb({r} {g} {b})"#);
            if let Some(weight) = weight {
                let _ = write!(out, r#";--button-fill:{weight}" data-fill"#);
            } else {
                out.push('"');
            }
        } else if let Some(weight) = weight {
            let _ = write!(out, " style=\"--button-fill:{weight}\" data-fill");
        }
        if enabled {
            ctx.write_event_attrs("press", out);
        }
        if let Some(on) = props.toggled {
            let _ = write!(out, " aria-pressed=\"{on}\"");
        }
        let a11y_label = props
            .accessible_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| props.icon_only.then_some(props.label.as_str()));
        if let Some(name) = a11y_label
            && !name.is_empty()
        {
            let _ = write!(out, " aria-label=\"{}\"", escape(name));
        }
        let shortcut = props.key.as_deref().filter(|s| !s.trim().is_empty());
        let description = props
            .description
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        // A custom hover label can temporarily suppress the browser title.
        // Keep a distinct action description available to assistive technology.
        if props.icon_only
            && let Some(detail) = description.filter(|text| Some(*text) != a11y_label)
        {
            let _ = write!(out, " aria-description=\"{}\"", escape(detail));
        }
        let title = description.or(a11y_label).unwrap_or(&props.label);
        if let Some(key) = shortcut {
            let _ = write!(out, " title=\"{} ({})\"", escape(title), escape(key));
        } else if (description.is_some() || props.icon_only) && !title.is_empty() {
            let _ = write!(out, " title=\"{}\"", escape(title));
        }
        live_attr(props.live, out);
        out.push('>');

        if !props.faces.is_empty() {
            render_faces(&props.faces, out);
        } else if let Some(icon) = props.icon {
            if props.role == Some(ButtonRole::Tile)
                && props.icon_only
                && props.additional_icons.is_empty()
            {
                tilo_ui_base::icons::tile::write_svg_with_time(
                    out,
                    icon,
                    props.calendar_day,
                    props.clock_minute,
                );
            }
            out.push_str(&ctx.icon_svg(icon));
            for glyph in props.additional_icons {
                out.push_str(&ctx.icon_svg(glyph));
            }
        }
        if !props.icon_only && props.faces.is_empty() && !props.label.is_empty() {
            let _ = write!(out, "<span>{}</span>", escape(&props.label));
        }
        write_icon_badge(props.count, props.dot, props.alert, out);
        if !props.icon_only
            && let Some(shortcut) = shortcut
        {
            let _ = write!(out, "<kbd class=\"w-kbd\">{}</kbd>", escape(shortcut));
        }
        out.push_str("</button>");
    }
}

impl AndroidRender for Button {
    fn render_android(props: ButtonProps, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode {
        let mut node = PlatformNode::new("tilo.android.Button", ctx.key())
            .text("label", props.label.clone())
            .text(
                "role",
                button_role_class(props.role, props.icon_only || !props.faces.is_empty()),
            )
            .flag("enabled", props.enabled && ctx.has_event("press"))
            .flag("iconOnly", props.icon_only)
            .semantics("Button", props.accessible_name.or(Some(props.label)));
        if let Some(icon) = props.icon {
            node = node.prop("icon", PlatformProp::Icon(icon.name().to_owned()));
        }
        if let Some(toggled) = props.toggled {
            node = node.flag("toggled", toggled);
        }
        if ctx.has_event("press") {
            node = node.event("press");
        }
        node
    }
}

// ── Text ────────────────────────────────────────────────────────────────────

impl WebRender for Text {
    fn render_web(props: TextProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let (tag, role_cls) = match props.role {
            TextRole::Display => ("h1", "role-display"),
            TextRole::LargeTitle => ("h1", "role-title-large"),
            TextRole::Title => ("h2", "role-title"),
            TextRole::Heading => ("h3", "role-heading"),
            TextRole::Subheading => ("h4", "role-subheading"),
            TextRole::Body => ("span", "role-body"),
            TextRole::Label => ("span", "role-label"),
            TextRole::Caption => ("span", "role-caption"),
            TextRole::Reading => ("p", "role-reading"),
            TextRole::Code => ("code", "role-code"),
        };
        let mut cls = format!("w-text {role_cls}");
        if props.secondary {
            cls.push_str(" secondary");
        }
        if props.path && !props.secret {
            cls.push_str(" path");
        }
        if props.numeric {
            cls.push_str(" numeric");
        }
        let mut style = String::new();
        // An explicit line count wins over the one-line truncation default,
        // as in the native text widget. A nowrap span cannot be clamped.
        if let Some(lines) = props.lines.filter(|n| *n > 1) {
            cls.push_str(" multiline");
            let _ = write!(style, "--lines:{lines};");
        } else if props.lines == Some(1) || props.truncate {
            cls.push_str(" truncate");
        }
        if let Some(weight) = fill_weight(ctx) {
            cls.push_str(" fill");
            let _ = write!(style, "--text-fill:{weight};");
        }
        match props.align {
            ParagraphAlign::Center => style.push_str("text-align:center;"),
            ParagraphAlign::End => style.push_str("text-align:end;"),
            ParagraphAlign::Justified => style.push_str("text-align:justify;"),
            ParagraphAlign::Start => {}
        }
        let _ = write!(out, "<{tag} class=\"{cls}\"");
        ctx.write_key_attr(out);
        if !style.is_empty() {
            let _ = write!(out, " style=\"{style}\"");
        }
        live_attr(props.live, out);
        out.push('>');
        if props.secret {
            let dots = "•".repeat(props.value.chars().count().clamp(6, 16));
            out.push_str(&dots);
        } else if props.path
            && let Some(lines) = props.lines.filter(|n| *n > 1)
        {
            out.push_str(&tilo_ui_base::page_css::file_label(
                &props.value,
                usize::try_from(lines).unwrap_or(2),
            ));
        } else if props.path
            && (props.lines == Some(1) || (props.lines.is_none() && props.truncate))
        {
            out.push_str(&tilo_ui_base::page_css::path_label(&props.value));
        } else {
            out.push_str(&escape(&props.value));
        }
        let _ = write!(out, "</{tag}>");
    }
}

impl AndroidRender for Text {
    fn render_android(props: TextProps, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode {
        PlatformNode::new("tilo.android.Text", ctx.key())
            .text("value", props.value.clone())
            .flag("secondary", props.secondary)
            .flag("numeric", props.numeric)
            .flag("truncate", props.truncate)
            .semantics("Label", Some(props.value))
    }
}

// ── TextInput ───────────────────────────────────────────────────────────────

impl WebRender for TextInput {
    fn render_web(props: TextInputProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = props
            .text
            .clone()
            .or_else(|| ctx.binding_text())
            .unwrap_or_else(|| props.value.state.get());
        let read_only = props.read_only || (props.text.is_some() && !ctx.has_binding());
        let multiline = !props.secret && props.lines.is_some_and(|n| n > 1);
        let mut cls = String::from("w-input");
        if props.title {
            cls.push_str(" title");
        }
        let message = props.message.as_deref().filter(|text| !text.is_empty());
        let error = matches!(props.message_tone, Some(crate::widget::MessageTone::Error));
        let invalid = props.invalid || (error && message.is_some());
        if invalid {
            cls.push_str(" invalid");
        }
        let submit = ctx.has_event("submit");
        let cancel = ctx.has_event("cancel");
        let write_field = |out: &mut String| {
            if invalid {
                out.push_str(" aria-invalid=\"true\"");
            }
            if let Some(text) = message {
                let _ = write!(out, " aria-description=\"{}\"", escape(text));
            }
            out.push_str(" data-a=\"edit\"");
            if cancel {
                out.push_str(if props.entry {
                    " data-entry-cancel"
                } else {
                    " data-field-cancel"
                });
            }
            if submit {
                out.push_str(" data-submit=\"1\"");
            }
        };
        if props.verbatim {
            cls.push_str(" mono");
        }
        if props.caret {
            cls.push_str(" caret");
        }
        let has_wrap = props.message.is_some();
        if has_wrap {
            out.push_str("<div class=\"w-field-wrap\">");
        }
        // Native as_title wraps visually but accepts one logical line.
        // Keep password fields on the browser's protected input path.
        let title = props.title && !props.secret && !multiline;
        if multiline || title {
            let rows = if title {
                1
            } else {
                props.lines.unwrap_or(3).clamp(2, 24)
            };
            let _ = write!(out, "<textarea class=\"{cls}\" rows=\"{rows}\"");
            if title {
                out.push_str(
                    r#" data-single-line data-autogrow aria-multiline="false" enterkeyhint="done""#,
                );
            }
            ctx.write_key_attr(out);
            write_field(out);
            if let Some(ph) = props.placeholder.as_deref() {
                let _ = write!(out, " placeholder=\"{}\"", escape(ph));
            }
            if let Some(name) = props.name.as_deref().or(props.placeholder.as_deref()) {
                let _ = write!(out, " aria-label=\"{}\"", escape(name));
            }
            if read_only {
                out.push_str(" readonly");
            }
            if !props.enabled {
                out.push_str(" disabled");
            }
            if props.autofocus {
                out.push_str(" autofocus");
            }
            let _ = write!(out, ">{}</textarea>", escape(&val));
        } else {
            let hint = props
                .placeholder_icon
                .filter(|_| props.placeholder.as_deref().is_some_and(|s| !s.is_empty()));
            if hint.is_some() && (props.entry || ctx.has_event("begin")) {
                cls.push_str(" entry");
            }
            if props.secret {
                out.push_str(r#"<div class="w-input-hint w-secret">"#);
            } else if hint.is_some() {
                out.push_str("<div class=\"w-input-hint\">");
            }
            let input_type = if props.secret { "password" } else { "text" };
            let _ = write!(out, "<input type=\"{input_type}\" class=\"{cls}\"");
            ctx.write_key_attr(out);
            write_field(out);
            if props.secret {
                out.push_str(r#" spellcheck="false" autocapitalize="off" autocorrect="off""#);
            }
            let _ = write!(out, " value=\"{}\"", escape(&val));
            if let Some(ph) = props.placeholder.as_deref() {
                let _ = write!(out, " placeholder=\"{}\"", escape(ph));
            }
            if let Some(name) = props.name.as_deref().or(props.placeholder.as_deref()) {
                let _ = write!(out, " aria-label=\"{}\"", escape(name));
            }
            if read_only {
                out.push_str(" readonly");
            }
            if !props.enabled {
                out.push_str(" disabled");
            }
            if props.autofocus {
                out.push_str(" autofocus");
            }
            out.push('>');
            if let Some(icon) = hint {
                out.push_str(&ctx.icon_svg(icon));
            }
            if props.secret {
                use tilo_ui_base::i18n::widget_text;
                use tilo_ui_base::icons::Icon;

                let disabled = if props.enabled { "" } else { " disabled" };
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-secret-toggle"{disabled}>"#
                );
                for (label, icon) in [
                    ("text-input-show-password", Icon::Eye),
                    ("text-input-hide-password", Icon::EyeOff),
                ] {
                    let name = escape(&widget_text(label));
                    let _ = write!(
                        out,
                        r#"<span role="img" aria-label="{name}" title="{name}">{}</span>"#,
                        ctx.icon_svg(icon)
                    );
                }
                out.push_str("</button>");
            }
            if hint.is_some() || props.secret {
                out.push_str("</div>");
            }
        }
        if has_wrap {
            let tone = if error { " tone-danger" } else { "" };
            let _ = write!(out, "<div class=\"w-field-msg{tone}\" role=\"status\">");
            if let Some(text) = message {
                if let Some(icon) = props.message_icon {
                    out.push_str(&ctx.icon_svg(icon));
                }
                let _ = write!(out, "<span>{}</span>", escape(text));
            }
            out.push_str("</div></div>");
        }
    }
}

// ── Badge ───────────────────────────────────────────────────────────────────

impl WebRender for Badge {
    fn render_web(props: BadgeProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let tone = props
            .tone
            .map(tone_class)
            .unwrap_or(if props.dot || props.count.is_some() {
                "tone-accent"
            } else {
                "tone-neutral"
            });
        if props.modified {
            out.push_str("<span class=\"w-dot tone-neutral\"");
            ctx.write_key_attr(out);
            out.push_str(" aria-label=\"Modified\"></span>");
            return;
        }
        if props.dot {
            let _ = write!(out, "<span class=\"w-dot {tone}\"");
            ctx.write_key_attr(out);
            out.push_str("></span>");
            return;
        }
        let text = if let Some(count) = props.count {
            if count <= 0 {
                return;
            }
            if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            }
        } else {
            props.text.unwrap_or_default()
        };
        if text.is_empty() {
            return;
        }
        let _ = write!(out, "<span class=\"w-badge {tone}\"");
        ctx.write_key_attr(out);
        let _ = write!(out, ">{}</span>", escape(&text));
    }
}

// ── Chip ────────────────────────────────────────────────────────────────────

impl WebRender for Chip {
    fn render_web(props: ChipProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let tone = tone_class(props.tone);
        let selected = if props.selected == Some(true) {
            " selected"
        } else {
            ""
        };
        let interactive = props.enabled && ctx.has_event("press");
        let removable = props.enabled && ctx.has_event("remove");
        // Opening and removing an attachment are independent keyboard targets.
        let split = interactive && removable;
        let tag = if interactive && !split {
            "button"
        } else {
            "span"
        };
        let _ = write!(out, "<{tag}");
        if interactive && !split {
            out.push_str(" type=\"button\"");
        }
        let _ = write!(out, " class=\"w-chip {tone}{selected}\"");
        ctx.write_key_attr(out);
        if split {
            out.push_str(r#"><button type="button" class="w-chip-body""#);
        }
        if interactive {
            ctx.write_event_attrs("press", out);
            if let Some(on) = props.selected {
                let _ = write!(out, " aria-pressed=\"{on}\"");
            }
        }
        if let Some(desc) = props
            .description
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let _ = write!(out, " title=\"{}\"", escape(desc));
        }
        live_attr(props.live, out);
        out.push('>');
        if !props.faces.is_empty() {
            render_faces(&props.faces, out);
        } else if let Some(icon) = props.icon {
            out.push_str(&ctx.icon_svg(icon));
        }
        out.push_str("<span>");
        if props.icon == Some(tilo_ui_base::icons::Icon::Paperclip) {
            out.push_str(&tilo_ui_base::page_css::path_label(&props.label));
        } else {
            out.push_str(&escape(&props.label));
        }
        out.push_str("</span>");
        if split {
            out.push_str("</button>");
        }
        if removable {
            let _ = write!(
                out,
                r#"<button type="button" class="w-chip-rm" aria-label="{} {}" data-stop-prop="true""#,
                escape(&tilo_ui_base::i18n::widget_text("Remove")),
                escape(&props.label),
            );
            ctx.write_event_attrs("remove", out);
            let _ = write!(
                out,
                ">{}</button>",
                ctx.icon_svg(tilo_ui_base::icons::Icon::X)
            );
        }
        let _ = write!(out, "</{tag}>");
    }
}

// ── Checkbox ────────────────────────────────────────────────────────────────

impl WebRender for Checkbox {
    fn render_web(props: CheckboxProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let checked = ctx
            .binding_bool()
            .unwrap_or_else(|| props.value.state.get());
        let disabled = if props.enabled { "" } else { " disabled" };
        out.push_str("<label class=\"w-checkbox\"");
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str("<input type=\"checkbox\"");
        ctx.write_key_attr(out);
        if ctx.has_event("check") {
            ctx.write_event_attrs("check", out);
        } else {
            out.push_str(" data-a=\"toggle\"");
        }
        if checked {
            out.push_str(" checked");
        }
        if props.indeterminate {
            out.push_str(" aria-checked=\"mixed\"");
        }
        out.push_str(disabled);
        out.push('>');
        if let Some(label) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<span>{}</span>", escape(label));
        }
        out.push_str("</label>");
    }
}

// ── ProgressBar ─────────────────────────────────────────────────────────────

impl WebRender for ProgressBar {
    fn render_web(props: ProgressBarProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let pct = props.value.map(|v| v.clamp(0.0, 1.0) * 100.0);
        let fill_cls = if let Some(tone) = props.tone {
            tone_class(tone)
        } else if props.level {
            let v = props.value.unwrap_or(0.0);
            let warn = props.warning.unwrap_or(0.6);
            let danger = props.danger.unwrap_or(0.85);
            if v >= danger {
                "tone-danger"
            } else if v >= warn {
                "tone-warning"
            } else {
                "tone-accent"
            }
        } else {
            "tone-accent"
        };
        out.push_str("<div class=\"w-progress\" role=\"progressbar\"");
        ctx.write_key_attr(out);
        if let Some(p) = pct {
            let _ = write!(
                out,
                " aria-valuenow=\"{:.0}\" aria-valuemin=\"0\" aria-valuemax=\"100\"",
                p
            );
        }
        if let Some(name) = props
            .label
            .as_deref()
            .or(props.accessible_name.as_deref())
            .filter(|s| !s.is_empty())
        {
            let _ = write!(out, " aria-label=\"{}\"", escape(name));
        }
        out.push('>');
        if let Some(label) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<div class=\"w-progress-label\">{}</div>",
                escape(label)
            );
        }
        out.push_str("<div class=\"w-progress-track\">");
        match pct {
            Some(p) => {
                let _ = write!(
                    out,
                    "<div class=\"w-progress-fill {fill_cls}\" style=\"width:{p:.1}%\"></div>"
                );
            }
            None => {
                let _ = write!(
                    out,
                    "<div class=\"w-progress-fill indeterminate {fill_cls}\"></div>"
                );
            }
        }
        out.push_str("</div></div>");
    }
}

// ── ProgressRing ────────────────────────────────────────────────────────────

// A progressbar's descendants are presentational in the accessibility tree.
// Keep the unit and the actual reading even when only the arc is painted.
fn reading_attrs(out: &mut String, label: Option<&str>, readout: Option<&str>) {
    let value = readout.filter(|s| !s.is_empty());
    let name = label.filter(|s| !s.is_empty());
    if let Some(name) = name.or(value) {
        let _ = write!(out, " aria-label=\"{}\"", escape(name));
    }
    if let Some(value) = value {
        let _ = write!(out, " aria-valuetext=\"{}\"", escape(value));
    }
}

impl ProgressRingSize {
    /// Diameter and stroke in CSS pixels. A countdown turns into a progress
    /// ring when paused, so the two must occupy exactly the same circle.
    pub fn web_dimensions(self) -> (f64, f64) {
        match self {
            Self::Small => (24.0, 3.0),
            Self::Regular => (96.0, 6.0),
            Self::Large => (112.0, 7.0),
        }
    }
}

impl WebRender for ProgressRing {
    fn render_web(props: ProgressRingProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let frac = props.value.clamp(0.0, 1.0);
        let (dim, stroke) = props.size.unwrap_or_default().web_dimensions();
        let r = (dim - stroke) / 2.0;
        let circ = 2.0 * std::f64::consts::PI * r;
        let dash = circ * frac;
        let color = match props.tone {
            Some(Tone::Danger) => "var(--tilo-danger)",
            Some(Tone::Warning) => "var(--tilo-warning)",
            Some(Tone::Success) => "var(--tilo-success)",
            Some(Tone::Info) => "var(--tilo-info)",
            _ if props.level && frac >= 0.85 => "var(--tilo-danger)",
            _ if props.level && frac >= 0.6 => "var(--tilo-warning)",
            _ => "var(--tilo-value-fill)",
        };
        out.push_str("<div class=\"w-ring\" role=\"progressbar\"");
        ctx.write_key_attr(out);
        reading_attrs(out, props.caption.as_deref(), props.readout.as_deref());
        let _ = write!(
            out,
            " aria-valuenow=\"{:.0}\" aria-valuemin=\"0\" aria-valuemax=\"100\">",
            frac * 100.0
        );
        // A round cap on a zero-length dash would leave a dot at the top.
        let opacity = u8::from(frac > 0.0);
        let cx = dim / 2.0;
        let _ = write!(
            out,
            "<svg width=\"{dim}\" height=\"{dim}\" viewBox=\"0 0 {dim} {dim}\">\
             <circle cx=\"{cx}\" cy=\"{cx}\" r=\"{r:.2}\" fill=\"none\" stroke=\"var(--tilo-value-track)\" stroke-width=\"{stroke}\"/>\
             <circle cx=\"{cx}\" cy=\"{cx}\" r=\"{r:.2}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{stroke}\" stroke-linecap=\"round\" \
              stroke-opacity=\"{opacity}\" stroke-dasharray=\"{dash:.2} {circ:.2}\" transform=\"rotate(-90 {cx} {cx})\"/></svg>"
        );
        if props.size != Some(ProgressRingSize::Small) {
            let readout = props
                .readout
                .unwrap_or_else(|| format!("{:.0}%", frac * 100.0));
            let _ = write!(
                out,
                "<div class=\"w-ring-center\"><span class=\"w-ring-val\">{}</span>",
                escape(&readout)
            );
            if let Some(cap) = props.caption.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(out, "<span class=\"w-ring-cap\">{}</span>", escape(cap));
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

// ── BarGauge ────────────────────────────────────────────────────────────────

impl WebRender for BarGauge {
    fn render_web(props: BarGaugeProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let frac = props.value.clamp(0.0, 1.0);
        let pct = frac * 100.0;
        let cls = if props.neutral {
            "tone-neutral"
        } else if frac >= props.danger.unwrap_or(0.85) {
            "tone-danger"
        } else if frac >= props.warning.unwrap_or(0.6) {
            "tone-warning"
        } else {
            "tone-accent"
        };
        let compact = if props.compact { " compact" } else { "" };
        let _ = write!(out, "<div class=\"w-gauge{compact}\" role=\"progressbar\"");
        ctx.write_key_attr(out);
        reading_attrs(out, props.label.as_deref(), props.readout.as_deref());
        let _ = write!(
            out,
            " aria-valuenow=\"{pct:.0}\" aria-valuemin=\"0\" aria-valuemax=\"100\">"
        );
        if props.label.is_some() || props.readout.is_some() {
            out.push_str("<div class=\"w-gauge-head\">");
            if let Some(l) = props.label.as_deref() {
                let _ = write!(out, "<span class=\"w-gauge-label\">{}</span>", escape(l));
            }
            if let Some(r) = props.readout.as_deref() {
                let _ = write!(out, "<span class=\"w-gauge-readout\">{}</span>", escape(r));
            }
            out.push_str("</div>");
        }
        let _ = write!(
            out,
            "<div class=\"w-progress-track\"><div class=\"w-progress-fill {cls}\" style=\"--gauge-rest:{:.2}%\"></div></div></div>",
            100.0 - pct
        );
    }
}

// ── Spinner ─────────────────────────────────────────────────────────────────

impl WebRender for Spinner {
    fn render_web(props: SpinnerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let inline = if props.beside.is_some() {
            " inline"
        } else {
            ""
        };
        let _ = write!(out, "<span class=\"w-spinner{inline}\" role=\"status\"");
        ctx.write_key_attr(out);
        if let Some(label) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(label));
        }
        out.push_str("><span class=\"w-spinner-ring\"></span></span>");
    }
}

// ── MenuButton ──────────────────────────────────────────────────────────────

impl WebRender for MenuButton {
    fn render_web(props: MenuButtonProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let key = ctx.key().to_owned();
        let open = ctx.is_menu_open(&key);
        let role = button_role_class(props.role, props.icon_only || !props.faces.is_empty());
        let size = size_class(props.size);
        let icon_only_cls = if props.icon_only && props.icon.is_some() {
            " icon-only"
        } else {
            ""
        };
        let open_cls = if open { " open" } else { "" };
        let _ = write!(out, "<div class=\"w-menu-wrap{open_cls}\"");
        ctx.write_key_attr(out);
        out.push('>');
        let _ = write!(
            out,
            "<button type=\"button\" class=\"w-btn {role}{size}{icon_only_cls}\" data-a=\"menu_toggle\" data-k=\"{}\" aria-haspopup=\"menu\" aria-expanded=\"{open}\"",
            escape(&key)
        );
        if props.icon_only || !props.faces.is_empty() {
            let _ = write!(
                out,
                " aria-label=\"{}\" title=\"{}\"",
                escape(&props.label),
                escape(&props.label)
            );
        }
        out.push('>');
        if !props.faces.is_empty() {
            render_faces(&props.faces, out);
        } else if let Some(icon) = props.icon {
            out.push_str(&ctx.icon_svg(icon));
        }
        if !props.icon_only && props.faces.is_empty() && !props.label.is_empty() {
            let _ = write!(out, "<span>{}</span>", escape(&props.label));
        }
        out.push_str("</button>");
        if open {
            out.push_str("<div class=\"w-menu-popup\" role=\"menu\">");
            if ctx.has_part("items") || ctx.has_part("") {
                ctx.render_part("items", out);
            } else {
                for item in &props.items {
                    if item.label.is_empty() {
                        out.push_str("<div class=\"w-menu-sep\" role=\"separator\"></div>");
                    } else {
                        let _ = write!(
                            out,
                            "<button type=\"button\" class=\"w-menu-item\" role=\"menuitem\"><span>{}</span></button>",
                            escape(&item.label)
                        );
                    }
                }
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

// ── Autocomplete ────────────────────────────────────────────────────────────

impl WebRender for Autocomplete {
    fn render_web(props: AutocompleteProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        out.push_str("<div class=\"w-autocomplete\"");
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str("<input type=\"text\" class=\"w-input\" role=\"combobox\"");
        if !ctx.has_binding() && ctx.has_event("change") {
            out.push_str(" data-input-event=\"change\"");
        } else {
            out.push_str(" data-a=\"edit\"");
        }
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{}\"", escape(&val));
        if let Some(ph) = props.placeholder.as_deref() {
            let _ = write!(
                out,
                " placeholder=\"{}\" aria-label=\"{}\"",
                escape(ph),
                escape(ph)
            );
        }
        if !props.enabled {
            out.push_str(" disabled");
        }
        if props.autofocus {
            out.push_str(" autofocus");
        }
        out.push('>');
        if !props.kinds.is_empty() {
            out.push_str("<div class=\"w-ac-kinds\">");
            for kind in &props.kinds {
                let active = if props.chosen.contains(kind) {
                    " selected"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-chip tone-neutral{active}\" data-a=\"fire\" data-ev=\"filter_kind\" data-k=\"{}\" data-val=\"{}\">{}</button>",
                    escape(ctx.key()),
                    escape(kind),
                    escape(kind)
                );
            }
            out.push_str("</div>");
        }
        if props.open_list || !val.is_empty() {
            if !props.suggestions.is_empty() {
                out.push_str("<div class=\"w-ac-list\" role=\"listbox\">");
                for sug in &props.suggestions {
                    let label = sug.label.as_deref().unwrap_or(&sug.value);
                    if sug.header {
                        let _ = write!(out, "<div class=\"w-ac-heading\">{}</div>", escape(label));
                    } else {
                        let sel = if props.selected.as_deref() == Some(sug.value.as_str()) {
                            " selected"
                        } else {
                            ""
                        };
                        let _ = write!(
                            out,
                            "<button type=\"button\" class=\"w-ac-item{sel}\" role=\"option\" data-a=\"fire\" data-ev=\"accept\" data-k=\"{}\" data-val=\"{}\">",
                            escape(ctx.key()),
                            escape(&sug.value)
                        );
                        if let Some(icon) = sug.icon {
                            out.push_str(&ctx.icon_svg(icon));
                        }
                        let _ = write!(out, "<span class=\"w-ac-label\">{}</span>", escape(label));
                        if let Some(sub) = sug.subtitle.as_deref() {
                            let _ = write!(out, "<span class=\"w-ac-sub\">{}</span>", escape(sub));
                        }
                        if let Some(det) = sug.detail.as_deref() {
                            let _ = write!(out, "<span class=\"w-ac-det\">{}</span>", escape(det));
                        }
                        out.push_str("</button>");
                    }
                }
                out.push_str("</div>");
            } else if let Some(status) = props.status.as_deref() {
                let _ = write!(out, "<div class=\"w-ac-status\">{}</div>", escape(status));
            }
        }
        out.push_str("</div>");
    }
}

// ── CodeEditor ──────────────────────────────────────────────────────────────

impl WebRender for CodeEditor {
    fn render_web(props: CodeEditorProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let code = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let rows = props
            .min_lines
            .unwrap_or_else(|| i64::try_from(code.lines().count().clamp(4, 24)).unwrap_or(24));
        out.push_str("<div class=\"w-code-editor\"");
        ctx.write_key_attr(out);
        out.push('>');
        if props.read_only {
            out.push_str("<pre class=\"w-code-pre\"");
            if props.min_lines.is_some() || props.max_lines.is_some() {
                out.push_str(" style=\"");
                if let Some(min) = props.min_lines {
                    let _ = write!(out, "min-block-size:{}lh;", min.max(1));
                }
                if let Some(max) = props.max_lines {
                    let _ = write!(out, "max-block-size:{}lh;", max.max(1));
                }
                out.push('"');
            }
            out.push_str("><code>");
            out.push_str(&escape(&code));
            out.push_str("</code></pre>");
        } else {
            let _ = write!(
                out,
                "<textarea class=\"w-input mono w-code-textarea\" rows=\"{rows}\" spellcheck=\"false\" data-a=\"edit\""
            );
            ctx.write_key_attr(out);
            if let Some(ph) = props.placeholder.as_deref() {
                let _ = write!(out, " placeholder=\"{}\"", escape(ph));
            }
            let _ = write!(out, ">{}</textarea>", escape(&code));
        }
        out.push_str("</div>");
    }
}

// ── InState ─────────────────────────────────────────────────────────────────

impl WebRender for InState {
    fn render_web(_props: InStateProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-in-state\" aria-hidden=\"true\"");
        ctx.write_key_attr(out);
        out.push('>');
        ctx.render_part("content", out);
        out.push_str("</div>");
    }
}
