//! Co-located Web (semantic HTML) and Android (`PlatformNode` IR) renderers for all 66 described
//! components in `tilo-ui` (`ui-core`).
//!
//! Auto-discovered by `tilo-component-scan` and wired onto `TOOLKIT` alongside Native
//! (`impl Described for W`), consuming the exact same typed `W::Props`.

use std::fmt::Write as _;

use tilo_ui_base::component::{
    AndroidRender, PlatformNode, PlatformRenderCtx, WebRender, WebRenderCtx,
};
use tilo_ui_base::page_css::escape;
use tilo_ui_base::widget::Tone;

use crate::control_hints::{ControlHints, ControlHintsProps};
use crate::widget::{
    Avatar, AvatarProps, Backdrop, BackdropProps, Banner, BannerKind, BannerProps, BarChip,
    BarChipProps, CanvasPlace, Card, CardGridProps, CardProps, ChangeMark, ChangeMarkProps, Charge,
    ChargeProps, ColorSwatchPicker, ColorSwatchPickerProps, ControlRow, ControlRowProps,
    CropEditor, CurveEditor, CurveEditorProps, DataTableProps, DateField, DateFieldProps,
    DatePicker, DatePickerProps, DeclaredInputHint, DeclaredModal, DeclaredPanel, DeclaredPopover,
    DeclaredPopoverButton, DeclaredTransport, DescribedCardGrid, DescribedList, DescribedTable,
    DescribedTreeView, DisclosureRow, DisclosureRowProps, DragRun, DragRunProps, DragSource,
    DragSourceProps, DropTarget, DropTargetProps, DropZone, DropZoneProps, Dropdown, DropdownProps,
    EditableLabel, EditableLabelProps, EmojiPane, EmojiPaneProps, EmptyState, EmptyStateProps,
    Facts, FactsProps, FloatingPanelProps, IconProps, IconWidget, Image, ImageCropEditorProps,
    ImageProps, InputHintProps, KeyHints, KeyHintsProps, Labelled, LabelledProps, ListRow,
    ListRowProps, MediaCard, MediaCardProps, MediaGrid, MediaGridProps, MediaTransportProps,
    ModalProps, NavList, NavListProps, ObjectHeader, ObjectHeaderProps, Page, PaintSurface,
    PaintSurfaceProps, PlaceProps, PopoverProps, PropertyList, PropertyListProps, QrProps,
    QrWidget, Readout, ReadoutProps, ScrollProps, Scrollable, Section, SectionDivider,
    SectionDividerProps, SectionProps, Sheet, SheetProps, SignalMeter, SignalMeterProps, Skeleton,
    SkeletonProps, Slider, SliderProps, StatusLine, StatusLineProps, Stepper, StepperProps,
    StrokePreview, StrokePreviewProps, Terminal, TerminalProps, TextStack, TextStackProps,
    TimePicker, TimePickerProps, Toggle, ToggleGroup, ToggleGroupProps, ToggleProps, Toolbar,
    ToolbarProps, TreeViewProps, ViewTabs, ViewTabsProps, VirtualListProps, WindowWell,
    WindowWellProps,
};

fn tone_cls(tone: Tone) -> &'static str {
    match tone {
        Tone::Presence(_) => "tone-accent",
        Tone::Success => "tone-success",
        Tone::Warning => "tone-warning",
        Tone::Danger => "tone-danger",
        Tone::Info => "tone-info",
        Tone::Neutral => "tone-neutral",
    }
}

fn initials(name: &str) -> String {
    let mut out: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect();
    if out.is_empty() {
        out.push('?');
    }
    out.to_uppercase()
}

fn write_resource_drag_attrs(resource: Option<&str>, title: Option<&str>, out: &mut String) {
    if let Some(res) = resource.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = write!(out, " draggable=\"true\" data-resource=\"{}\"", escape(res));
        if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = write!(out, " data-title=\"{}\"", escape(t));
        }
    }
}

// ── Card & CardGrid ─────────────────────────────────────────────────────────

impl WebRender for Card {
    fn render_web(props: CardProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let interactive = ctx.has_event("activate") || props.item.is_some();
        let sel = if props.selected { " selected" } else { "" };
        let click = if interactive { " interactive" } else { "" };
        let _ = write!(out, "<section class=\"w-card{sel}{click}\"");
        if props.preview {
            out.push_str(" data-preview");
        }
        if props.compact && !ctx.has_part("tools") {
            out.push_str(" data-compact");
        }
        ctx.write_key_attr(out);
        let drag_res = props
            .item
            .as_ref()
            .map(|r| r.0.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| ctx.presented_resource());
        write_resource_drag_attrs(drag_res, props.title.as_deref(), out);
        let has_tools = ctx.has_part("tools");
        if let Some(a11y) = props
            .accessible_name
            .as_deref()
            .or(props.title.as_deref())
            .filter(|s| !s.is_empty())
        {
            let _ = write!(out, " aria-label=\"{}\"", escape(a11y));
            // A standalone action is a button. A button's descendants are
            // presentational, so keep groups with their own controls intact.
            if !props.activate.is_none() && !has_tools && ctx.has_only_label_content() {
                out.push_str(r#" role="button""#);
                // Only choices that declare selection have a pressed state.
                if ctx.raw_prop_text("selected").is_some() {
                    let _ = write!(out, r#" aria-pressed="{}""#, props.selected);
                }
            }
        }
        if interactive {
            ctx.write_event_attrs("activate", out);
            out.push_str(" tabindex=\"0\"");
        }
        out.push('>');
        if props.title.as_deref().is_some_and(|s| !s.is_empty()) || props.icon.is_some() {
            out.push_str("<header class=\"w-card-head\">");
            if let Some(icon) = props.icon {
                out.push_str(&ctx.icon_svg(icon));
            }
            if let Some(t) = props.title.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(out, "<h3 class=\"w-card-title\">{}</h3>", escape(t));
            }
            if let Some(c) = props.count
                && c > 0
            {
                let _ = write!(out, "<span class=\"w-badge tone-neutral\">{c}</span>");
            }
            out.push_str("</header>");
        }
        out.push_str("<div class=\"w-card-body\">");
        if ctx.has_part("body") {
            ctx.render_part("body", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
        if has_tools {
            out.push_str(r#"<div class="w-hover-toolbar" role="toolbar" data-stop-prop="true">"#);
            ctx.render_part("tools", out);
            out.push_str("</div>");
        }
        out.push_str("</section>");
    }
}

impl AndroidRender for Card {
    fn render_android(props: CardProps, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode {
        let mut node = PlatformNode::new("tilo.android.Card", ctx.key())
            .flag("selected", props.selected)
            .part("body", ctx.render_part("body"))
            .semantics("Group", props.accessible_name.or(props.title.clone()));
        if let Some(title) = props.title {
            node = node.text("title", title);
        }
        if ctx.has_event("activate") {
            node = node.event("activate");
        }
        node
    }
}

impl WebRender for DescribedCardGrid {
    fn render_web(props: CardGridProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-card-grid\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if ctx.has_part("cards") {
            ctx.render_part("cards", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

// ── Section, DisclosureRow, Labelled, Page, Scrollable ──────────────────────

impl WebRender for Section {
    fn render_web(props: SectionProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let open = props.expanded.unwrap_or(true);
        out.push_str("<section class=\"w-section\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref().or(props.title.as_deref()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if let Some(title) = props.title.as_deref().filter(|s| !s.is_empty()) {
            if props.collapsible {
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-section-head collapsible\" aria-expanded=\"{open}\""
                );
                if ctx.has_event("toggle") {
                    ctx.write_event_attrs("toggle", out);
                }
                let _ = write!(
                    out,
                    "><span>{}</span><span class=\"w-chevron\">{}</span></button>",
                    escape(title),
                    if open { "▾" } else { "▸" }
                );
            } else {
                let _ = write!(out, "<h2 class=\"w-section-head\">{}</h2>", escape(title));
            }
        }
        if open {
            out.push_str("<div class=\"w-section-body\">");
            if ctx.has_part("content") {
                ctx.render_part("content", out);
            } else {
                ctx.render_default_children(out);
            }
            out.push_str("</div>");
        }
        out.push_str("</section>");
    }
}

impl WebRender for DisclosureRow {
    fn render_web(props: DisclosureRowProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let open = props.expanded.unwrap_or(false);
        let dense = if props.dense { " dense" } else { "" };
        let open_attr = match props.expanded {
            Some(true) => " data-expanded open",
            Some(false) => " data-expanded",
            None => "",
        };
        let _ = write!(
            out,
            "<details class=\"w-disclosure{dense}\" data-tilo-component=\"disclosure-row\"{open_attr}"
        );
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str("<summary class=\"w-disclosure-header\"");
        if ctx.has_event("toggle") {
            ctx.write_event_attrs("toggle", out);
        }
        out.push('>');
        let _ = write!(
            out,
            "<span class=\"w-disclosure-chevron\" aria-hidden=\"true\">{}</span>",
            ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronRight)
        );
        if let Some(person) = props.who.as_ref() {
            let _ = write!(
                out,
                "<span class=\"w-avatar small\" title=\"{}\">{}</span>",
                escape(&person.name),
                escape(&initials(&person.name))
            );
        } else if let Some(icon) = props.icon {
            out.push_str("<span class=\"w-row-icon\">");
            out.push_str(&ctx.icon_svg(icon));
            out.push_str("</span>");
        }
        out.push_str("<span class=\"w-disclosure-main\">");
        let _ = write!(
            out,
            "<span class=\"w-disclosure-title\">{}</span>",
            escape(&props.title)
        );
        if let Some(sec) = props.secondary.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<span class=\"w-disclosure-sub\">{}</span>",
                escape(sec)
            );
        }
        out.push_str("</span>");
        if let Some(side) = props.side.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<span class=\"w-row-meta\">{}</span>", escape(side));
        }
        if ctx.has_part("trailing") {
            out.push_str("<span class=\"w-disclosure-trail\" data-stop-prop=\"true\">");
            ctx.render_part("trailing", out);
            out.push_str("</span>");
        }
        out.push_str("</summary>");
        // Always render body for uncontrolled disclosures (expanded: None) so native <details>
        // expands cleanly without a roundtrip, and whenever open or without a toggle handler.
        if props.expanded.is_none() || open || !ctx.has_event("toggle") {
            out.push_str("<div class=\"w-disclosure-body\">");
            if ctx.has_part("body") {
                ctx.render_part("body", out);
            } else {
                ctx.render_default_children(out);
            }
            out.push_str("</div>");
        }
        out.push_str("</details>");
    }
}

impl WebRender for Labelled {
    fn render_web(props: LabelledProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-labelled\"");
        ctx.write_key_attr(out);
        out.push('>');
        let _ = write!(
            out,
            "<label class=\"w-labelled-label\">{}</label>",
            escape(&props.label)
        );
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        if let Some(desc) = props.description.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-field-msg\">{}</div>", escape(desc));
        }
        out.push_str("</div>");
    }
}

impl WebRender for Page {
    fn render_web(
        _props: <Self as tilo_ui_base::component::Described>::Props,
        ctx: &mut WebRenderCtx<'_>,
        out: &mut String,
    ) {
        out.push_str("<div class=\"w-page\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for Scrollable {
    fn render_web(props: ScrollProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let mut cls = String::from("w-scroll");
        if props.strip && !props.both {
            cls.push_str(" strip");
        }
        if props.across {
            cls.push_str(" across");
        }
        if props.fill_height {
            cls.push_str(" fill");
        }
        let _ = write!(out, "<div class=\"{cls}\"");
        ctx.write_key_attr(out);
        if let Some(px) = props.height_limit() {
            let _ = write!(out, r#" style="max-height:{px}px;flex:0 1 auto""#);
        }
        if let Some(name) = props.keep.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, r#" data-keep="{}""#, escape(name));
        }
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        // The page tells the part of the content on screen as it moves, as the native scroll does.
        if ctx.has_event("in_view") {
            out.push_str(" data-in-view");
        }
        out.push('>');
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

// ── ListRow, ControlRow, VirtualList, DataTable, TreeView, NavList ──────────

fn status_mark(
    ctx: &WebRenderCtx<'_>,
    out: &mut String,
    mark: Option<tilo_ui_base::icons::Icon>,
    label: Option<&str>,
    tone: Tone,
) {
    let Some(icon) = mark else { return };
    let dot = icon == tilo_ui_base::icons::Icon::Circle && tone != Tone::Neutral;
    let shape = if dot { " status-dot" } else { "" };
    let _ = write!(out, r#"<span class="w-row-icon {}{shape}""#, tone_cls(tone));
    if let Some(label) = label.filter(|label| !label.is_empty()) {
        let _ = write!(out, " role=\"img\" aria-label=\"{}\"", escape(label));
    } else {
        out.push_str(" aria-hidden=\"true\"");
    }
    out.push('>');
    if !dot {
        out.push_str(&ctx.icon_svg(icon));
    }
    out.push_str("</span>");
}

fn row_facts(props: &ListRowProps, ctx: &WebRenderCtx<'_>, out: &mut String) {
    if let Some(meta) = props.meta.as_deref().filter(|s| !s.is_empty()) {
        let tone = tone_cls(props.meta_tone);
        let _ = write!(
            out,
            r#"<span class="w-row-meta {tone}">{}</span>"#,
            escape(meta)
        );
    }
    if props.count > 0 {
        let _ = write!(
            out,
            r#"<span class="w-badge tone-neutral">{}</span>"#,
            props.count
        );
    }
    status_mark(
        ctx,
        out,
        props.mark,
        props.mark_label.as_deref(),
        props.tone,
    );
}

fn write_mark_ink(out: &mut String, icon: tilo_ui_base::icons::Icon, ctx: &WebRenderCtx<'_>) {
    if let Some([r, g, b]) = icon.provider_ink(ctx.theme()) {
        let _ = write!(out, r#" style="--provider-ink:rgb({r} {g} {b})""#);
    }
}

impl WebRender for ListRow {
    fn render_web(props: ListRowProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let digits = props.column_digits();
        let interactive = ctx.has_event("activate") || props.item.is_some();
        let preview = props.preview_lines() > 1
            && props.secondary.as_deref().is_some_and(|s| !s.is_empty())
            && props.meta.as_deref().is_some_and(|s| !s.is_empty())
            && props.checkbox.is_none();
        let under_facts = props.avatar.is_none()
            && (preview
                || (props.subtitle.as_deref().is_some_and(|s| !s.is_empty()) && !props.wrap_title));
        let mut cls = String::from("w-list-row");
        if props.emphasized {
            cls.push_str(" emphasized");
        }
        if props.selected {
            cls.push_str(" selected");
        }
        if props.dense {
            cls.push_str(" dense");
        }
        if props.quiet {
            cls.push_str(" quiet");
        }
        if interactive {
            cls.push_str(" interactive");
        }
        // A standalone choice that leads to the next step is a button.
        // Keep list semantics for resource rows and rows with their own
        // controls, whose children must stay in the accessibility tree.
        let launch = props.tile
            && props.icon.is_some()
            && !props.file_icon
            && props.choice.is_none()
            && !props.mixed
            && !ctx.has_part("leading");
        let role = if interactive
            && (props.disclosure || launch)
            && props.item.is_none()
            && props.checkbox.is_none()
            && !ctx.has_part("below")
            && !ctx.has_part("trailing")
        {
            "button"
        } else {
            "listitem"
        };
        let _ = write!(out, "<div class=\"{cls}\" role=\"{role}\"");
        if launch && role == "button" && !props.title.is_empty() {
            let _ = write!(out, r#" aria-label="{}""#, escape(&props.title));
            if let Some(status) = props.secondary.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(out, r#" aria-description="{}""#, escape(status));
            }
        }
        ctx.write_key_attr(out);
        let drag_res = props
            .item
            .as_ref()
            .map(|r| r.0.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| ctx.presented_resource());
        write_resource_drag_attrs(drag_res, Some(props.title.as_str()), out);
        if interactive {
            ctx.write_event_attrs("activate", out);
            out.push_str(" tabindex=\"0\"");
        }
        out.push('>');
        if let Some(checked) = props.checkbox.as_ref() {
            let is_checked = checked.state.get();
            let _ = write!(
                out,
                "<label class=\"w-row-check-target {}\" data-stop-prop=\"true\"><input type=\"checkbox\" class=\"w-row-check\" data-a=\"fire\" data-ev=\"check\" data-k=\"{}\" data-stop-prop=\"true\" aria-label=\"{}\"{}></label>",
                tone_cls(props.tone),
                escape(ctx.key()),
                escape(&props.title),
                if is_checked { " checked" } else { "" }
            );
        }
        if ctx.has_part("leading") {
            out.push_str("<div class=\"w-row-lead\">");
            ctx.render_part("leading", out);
            out.push_str("</div>");
        } else if props.aspect == Some(tilo_ui_base::widget::MediaAspect::Portrait) {
            media_art(
                ctx,
                out,
                props.picture.as_ref().map(|p| p.src.as_str()),
                None,
                &props.title,
                tilo_ui_base::widget::MediaAspect::Portrait,
                None,
            );
        } else if let Some(index) = props.chart_index.and_then(|i| usize::try_from(i).ok()) {
            let _ = write!(
                out,
                r#"<span class="w-row-icon" aria-hidden="true"><span class="w-legend-swatch" style="background:{}"></span></span>"#,
                ctx.chart_color(index)
            );
        } else if let Some(icon) = props.glyph() {
            if props.file_icon {
                out.push_str(if props.tile {
                    r#"<span class="w-row-icon file-preview large">"#
                } else {
                    r#"<span class="w-row-icon file-preview">"#
                });
                tilo_ui_base::icons::tile::preview::write_svg(out, icon);
            } else if props.tile && props.checkbox.is_none() {
                out.push_str(r#"<span class="w-icon app-tile w-row-icon" style=""#);
                tilo_ui_base::icons::tile::write_stops(out, icon.name());
                out.push_str(r#"">"#);
                tilo_ui_base::icons::tile::write_svg(out, icon);
            } else {
                out.push_str(r#"<span class="w-row-icon""#);
                write_mark_ink(out, icon, ctx);
                out.push('>');
            }
            out.push_str(&ctx.icon_svg(icon));
            if props.file_icon {
                local_picture(out, props.picture.as_ref().map(|p| p.src.as_str()));
            }
            out.push_str("</span>");
        } else if let Some(person) = props.avatar.as_ref() {
            let av_name = person
                .who
                .as_ref()
                .map(|w| w.name.as_str())
                .or(person.name.as_deref())
                .unwrap_or("");
            let _ = write!(
                out,
                "<span class=\"w-avatar small\" title=\"{}\">{}</span>",
                escape(av_name),
                escape(&initials(av_name))
            );
        }
        out.push_str("<div class=\"w-row-main\">");
        out.push_str("<div class=\"w-row-title-line\">");
        if let Some(prefix) = props.prefix.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<span class=\"w-row-prefix\">{}</span>",
                escape(prefix)
            );
        }
        let _ = write!(
            out,
            "<span class=\"w-row-title{}\">{}</span>",
            if props.wrap_title { " multiline" } else { "" },
            if props.file_icon && props.wrap_title {
                tilo_ui_base::page_css::wrapping_path_label(&props.title)
            } else if props.file_icon {
                tilo_ui_base::page_css::path_label(&props.title)
            } else {
                escape(&props.title)
            }
        );
        if let Some(badge) = props.badge.as_deref().filter(|s| !s.is_empty()) {
            let tone = tone_cls(props.tone);
            let _ = write!(
                out,
                "<span class=\"w-badge {tone}\">{}</span>",
                escape(badge)
            );
        }
        if under_facts {
            out.push_str(r#"<span class="w-row-facts">"#);
            row_facts(&props, ctx, out);
            out.push_str("</span>");
        }
        out.push_str("</div>");
        if let Some(subject) = props.subtitle.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<div class=\"w-row-subtitle\">{}</div>",
                escape(subject)
            );
        }
        if let Some(sec) = props.secondary.as_deref().filter(|s| !s.is_empty()) {
            if props.preview_lines() > 1 {
                let _ = write!(
                    out,
                    r#"<div class="w-row-sub multiline" style="--lines:{}">{}</div>"#,
                    props.preview_lines(),
                    escape(sec)
                );
            } else {
                let _ = write!(out, "<div class=\"w-row-sub\">{}</div>", escape(sec));
            }
        }
        if let Some(note) = props.note.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-row-note\">{}</div>", escape(note));
        }
        if ctx.has_part("below") {
            // The preview belongs to the row's hit area. Interactive children
            // handle their own events, just as they do in the title line.
            out.push_str("<div class=\"w-row-below\">");
            ctx.render_part("below", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
        if !under_facts {
            row_facts(&props, ctx, out);
        }
        let value = props.value.as_deref().unwrap_or_default();
        if digits > 0 {
            let _ = write!(
                out,
                r#"<span class="w-row-val" style="min-width:min({digits}ch,35%);text-align:end">{}</span>"#,
                escape(value)
            );
        } else if !value.is_empty() {
            let _ = write!(out, "<span class=\"w-row-val\">{}</span>", escape(value));
        }
        if ctx.has_part("trailing") {
            out.push_str("<div class=\"w-row-trail\" data-stop-prop=\"true\">");
            ctx.render_part("trailing", out);
            out.push_str("</div>");
        }
        if props.disclosure {
            let _ = write!(
                out,
                "<span class=\"w-row-chevron\" aria-hidden=\"true\">{}</span>",
                ctx.icon_svg(tilo_ui_base::icons::Icon::ChevronRight)
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for ControlRow {
    fn render_web(props: ControlRowProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let sel = if props.selected { " selected" } else { "" };
        let _ = write!(out, "<div class=\"w-control-row{sel}\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        if ctx.has_event("choose") {
            ctx.write_event_attrs("choose", out);
        }
        out.push('>');
        if let Some(l) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<span class=\"w-control-row-label\">{}</span>",
                escape(l)
            );
        }
        if ctx.has_part("children") {
            ctx.render_part("children", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for DescribedList {
    fn render_web(props: VirtualListProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-vlist\" role=\"list\"");
        ctx.write_key_attr(out);
        if ctx.has_event("opened") && ctx.has_event("closed") {
            out.push_str(" data-opens-item");
            if let Some(item) = &props.open {
                let _ = write!(out, r#" data-open-item="{}""#, escape(&item.0));
            }
        } else if ctx.has_event("activate") {
            out.push_str(r#" data-opens-item="activate""#);
        }
        if ctx.has_event("select_value") {
            out.push_str(" data-select-value");
            if let Some(value) = &props.reveal
                && props
                    .chosen_values
                    .as_ref()
                    .is_some_and(|chosen| chosen.contains(value))
            {
                let _ = write!(out, r#" data-reveal-value="{}""#, escape(value));
            }
            if props.multi_select && ctx.has_event("selected_values") {
                out.push_str(" data-select-many");
            }
        }
        if props.follow_end {
            out.push_str(r#" data-follow-end="true""#);
            if props.unseen_from.is_some() {
                out.push_str(" data-has-unread");
            }
        }
        if props.page_column {
            out.push_str(" data-page-column");
        }
        if props.at_measure {
            out.push_str(r#" data-at-measure="1""#);
        }
        if props.dialogue {
            out.push_str(r#" data-dialogue="1""#);
            if props.follow_end {
                let label = tilo_ui_base::i18n::widget_format("conversation-questions", &[]);
                let _ = write!(out, r#" data-questions="{}""#, escape(&label));
            }
        }
        if let Some((start, count, total)) = ctx.rows_window() {
            let _ = write!(
                out,
                " data-row-start=\"{start}\" data-row-count=\"{count}\" data-row-total=\"{total}\""
            );
        }
        // The page tells the first and last row on screen as they change, as the native list does.
        if ctx.has_event("in_view") {
            out.push_str(" data-in-view");
        }
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        ctx.render_rows("rows", out);
        out.push_str("</div>");
        if props.follow_end {
            use crate::widget::jump::Jump;
            out.push_str(r#"<div class="w-history-jump">"#);
            for jump in Jump::ALL {
                let target = match jump {
                    Jump::Unread => "unread",
                    Jump::Present => "latest",
                };
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-btn" data-jump="{target}">{}{}</button>"#,
                    ctx.icon_svg(jump.icon()),
                    escape(&jump.label()),
                );
            }
            out.push_str("</div>");
        }
    }
}

impl WebRender for DescribedTable {
    fn render_web(props: DataTableProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-table-wrap\"");
        ctx.write_key_attr(out);
        out.push_str("><table class=\"w-table\"");
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if !props.columns.is_empty() {
            out.push_str("<thead><tr>");
            for col in &props.columns {
                let _ = write!(out, "<th>{}</th>", escape(&col.header));
            }
            out.push_str("</tr></thead>");
        }
        out.push_str("<tbody>");
        if ctx.has_part("rows") {
            ctx.render_part("rows", out);
        } else {
            ctx.render_rows("rows", out);
        }
        out.push_str("</tbody></table></div>");
    }
}

impl WebRender for DescribedTreeView {
    fn render_web(props: TreeViewProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-tree\" role=\"tree\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if ctx.has_part("nodes") {
            ctx.render_part("nodes", out);
        } else {
            ctx.render_rows("nodes", out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for NavList {
    fn render_web(props: NavListProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let rail = if props.rail { " rail" } else { "" };
        let _ = write!(out, "<nav class=\"w-nav-list{rail}\"");
        ctx.write_key_attr(out);
        if let Some(t) = props.title.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(t));
        }
        out.push('>');
        if ctx.has_part("items") || ctx.has_part("") {
            ctx.render_part("items", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</nav>");
    }
}

// ── Toggle, Slider, ToggleGroup, ViewTabs, Dropdown, Date/Time ──────────────

impl WebRender for Toggle {
    fn render_web(props: ToggleProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let checked = props
            .shown
            .or_else(|| ctx.binding_bool())
            .unwrap_or_else(|| props.value.state.get());
        let dis = if props.enabled { "" } else { " disabled" };
        out.push_str("<label class=\"w-toggle\"");
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str("<input type=\"checkbox\" role=\"switch\"");
        ctx.write_key_attr(out);
        if ctx.has_event("check") {
            ctx.write_event_attrs("check", out);
        } else {
            out.push_str(" data-a=\"toggle\"");
        }
        if checked {
            out.push_str(" checked");
        }
        if let Some(name) = props.accessible_name.as_deref().or(props.label.as_deref()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(name));
        }
        out.push_str(dis);
        out.push_str("><span class=\"w-toggle-track\"></span>");
        if let Some(label) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<span class=\"w-toggle-label\">{}</span>",
                escape(label)
            );
        }
        out.push_str("</label>");
    }
}

impl AndroidRender for Toggle {
    fn render_android(props: ToggleProps, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode {
        let mut node = PlatformNode::new("tilo.android.Switch", ctx.key())
            .flag(
                "checked",
                props.shown.unwrap_or_else(|| props.value.state.get()),
            )
            .flag("enabled", props.enabled)
            .semantics("Switch", props.accessible_name.or(props.label.clone()));
        if let Some(label) = props.label {
            node = node.text("label", label);
        }
        if ctx.has_event("check") {
            node = node.event("check");
        }
        node
    }
}

impl WebRender for Slider {
    fn render_web(props: SliderProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_float()
            .unwrap_or_else(|| props.value.state.get());
        let label = props.label.clone().unwrap_or_default();
        let enabled = props.enabled;
        let level = props.level;
        let shows_value = props.shows_value;
        let slider = <Slider as tilo_ui_base::component::Described>::from_props(ctx.key(), props);
        let (min, max, val, spoken) = slider.presentation(val);
        let step = slider
            .step_size()
            .map_or_else(|| "any".to_owned(), |v| v.to_string());
        let pct = if max > min {
            (val - min) / (max - min) * 100.0
        } else {
            0.0
        };
        out.push_str(if level {
            r#"<div class="w-slider level""#
        } else {
            r#"<div class="w-slider""#
        });
        ctx.write_key_attr(out);
        out.push('>');
        if !label.is_empty() {
            let _ = write!(
                out,
                r#"<span class="w-slider-label">{}</span>"#,
                escape(&label)
            );
        }
        let _ = write!(
            out,
            r#"<input type="range" class="w-slider-input" min="{min}" max="{max}" step="{step}" value="{val}" style="--w-pct:{pct:.3}%" aria-valuetext="{spoken}""#
        );
        if !label.is_empty() {
            let _ = write!(out, r#" aria-label="{}""#, escape(&label));
        }
        ctx.write_key_attr(out);
        if ctx.has_event("change") && !ctx.has_binding() {
            out.push_str(r#" data-a="slide""#);
        } else {
            out.push_str(r#" data-a="edit""#);
        }
        if !enabled || min >= max {
            out.push_str(" disabled");
        }
        out.push('>');
        if shows_value {
            let _ = write!(
                out,
                r#"<span class="w-text secondary numeric">{spoken}</span>"#
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for ToggleGroup {
    fn render_web(props: ToggleGroupProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let fill = if props.fill { " fill" } else { "" };
        let caption = props.caption.as_deref().filter(|text| !text.is_empty());
        if let Some(text) = caption {
            let _ = write!(
                out,
                r#"<div class="w-seg-field{fill}"><span class="w-text role-caption secondary">{}</span>"#,
                escape(text)
            );
        }
        let _ = write!(
            out,
            "<div class=\"w-seg-group w-toggle-group{fill}\" role=\"radiogroup\""
        );
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref().or(props.caption.as_deref()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        let selected =
            crate::widget::toggle_group::component::chosen_at(props.selected, &props.options);
        // Some strips bind an index. Others are a row of actions, each
        // addressed by its own key (including choices created by a loop).
        let mut actions = Vec::with_capacity(props.options.len());
        ctx.visit_items("options", |item| {
            let mut attrs = String::new();
            if item.has_event("press") {
                item.write_event_attrs("press", &mut attrs);
            }
            actions.push(attrs);
        });
        for (i, opt) in props.options.iter().enumerate() {
            let sel = selected == i;
            let cls = if sel { "w-seg active" } else { "w-seg" };
            let _ = write!(
                out,
                r#"<button type="button" class="{cls}" role="radio" aria-checked="{sel}""#
            );
            if let Some(attrs) = actions.get(i).filter(|attrs| !attrs.is_empty()) {
                out.push_str(attrs);
            } else {
                let _ = write!(
                    out,
                    r#" data-a="fire" data-ev="change" data-k="{}" data-val="{i}""#,
                    escape(ctx.key())
                );
            }
            if !props.enabled || !opt.enabled {
                out.push_str(" disabled");
            }
            out.push('>');
            if let Some(icon) = opt.icon {
                out.push_str(&ctx.icon_svg(icon));
            }
            if !opt.label.is_empty() {
                let _ = write!(out, "<span>{}</span>", escape(&opt.label));
            }
            out.push_str("</button>");
        }
        if caption.is_some() {
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for ViewTabs {
    fn render_web(props: ViewTabsProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let fill = if props.fill { " fill" } else { "" };
        let _ = write!(
            out,
            "<div class=\"w-seg-group w-view-tabs{fill}\" role=\"tablist\""
        );
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        for (i, tab) in props.tabs.iter().enumerate() {
            let sel = props.selected == i64::try_from(i).ok();
            let cls = if sel { "w-seg active" } else { "w-seg" };
            let _ = write!(
                out,
                "<button type=\"button\" class=\"{cls}\" role=\"tab\" aria-selected=\"{sel}\" \
                 data-a=\"fire\" data-ev=\"change\" data-k=\"{}\" data-val=\"{i}\"",
                escape(ctx.key())
            );
            if !props.enabled {
                out.push_str(" disabled");
            }
            out.push('>');
            if let Some(icon) = tab.icon {
                out.push_str(&ctx.icon_svg(icon));
            }
            if !tab.label.is_empty() {
                let _ = write!(out, "<span>{}</span>", escape(&tab.label));
            }
            out.push_str("</button>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for Dropdown {
    fn render_web(props: DropdownProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let current = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let fill = if props.fill { " fill" } else { "" };
        let _ = write!(
            out,
            "<select class=\"w-select{fill}\" data-a=\"fire\" data-ev=\"change\""
        );
        ctx.write_key_attr(out);
        if let Some(cap) = props.caption.as_deref().or(props.placeholder.as_deref()) {
            let _ = write!(out, " aria-label=\"{}\"", escape(cap));
        }
        if !props.enabled {
            out.push_str(" disabled");
        }
        out.push('>');
        for (i, opt) in props.options.iter().enumerate() {
            let val = props
                .values
                .get(i)
                .map(String::as_str)
                .unwrap_or(opt.as_str());
            let sel = val == current || opt == &current;
            let _ = write!(
                out,
                "<option value=\"{}\"{}>{}</option>",
                escape(val),
                if sel { " selected" } else { "" },
                escape(opt)
            );
        }
        out.push_str("</select>");
    }
}

impl WebRender for EditableLabel {
    fn render_web(props: EditableLabelProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        let ph = props.placeholder.as_deref().unwrap_or("");
        let title_cls = if props.title { " title" } else { "" };
        let _ = write!(
            out,
            "<input type=\"text\" class=\"w-input w-editable-label{title_cls}\" data-a=\"edit\""
        );
        ctx.write_key_attr(out);
        let _ = write!(
            out,
            " value=\"{}\" placeholder=\"{}\">",
            escape(&val),
            escape(ph)
        );
    }
}

impl WebRender for DateField {
    fn render_web(props: DateFieldProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .or(props.at)
            .unwrap_or_else(|| props.value.state.get());
        let date_part = val.split('T').next().unwrap_or(&val);
        let paired = ctx.has_part("time");
        if paired {
            out.push_str(r#"<div class="w-date-time" role="group""#);
            if let Some(label) = props.label.as_deref() {
                let _ = write!(out, r#" aria-label="{}""#, escape(label));
            }
            out.push('>');
        }
        out.push_str("<input type=\"date\" class=\"w-input\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{}\"", escape(date_part));
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        if paired {
            ctx.render_part("time", out);
            out.push_str("</div>");
        }
    }
}

/// A navigator follows the app's day, including when a shortcut or an
/// action elsewhere moves it. Its arrows keep the day when possible.
fn month_navigator(
    props: &DatePickerProps,
    selected: Option<jiff::civil::Date>,
    ctx: &WebRenderCtx<'_>,
    out: &mut String,
) {
    use tilo_ui_base::{format, icons::Icon};
    let today = tilo_ui_base::clock::today();
    let anchor = selected.unwrap_or(today);
    let first = anchor.first_of_month();
    let week = format::week();
    let offset = i64::from(first.weekday().since(format::first_weekday()));
    let start = first.saturating_sub(jiff::Span::new().days(offset));
    let end = first.saturating_add(jiff::Span::new().days(41 - offset));
    let marked: std::collections::BTreeSet<_> = props
        .marked
        .iter()
        .filter_map(|s| tilo_ui_base::component::moment_day(s))
        .filter(|day| *day >= start && *day <= end)
        .collect();
    out.push_str(r#"<div class="w-mini-month" role="group""#);
    if let Some(label) = &props.label {
        let _ = write!(out, r#" aria-label="{}""#, escape(label));
    }
    let _ = write!(
        out,
        r#"><div class="w-mini-heading"><strong aria-live="polite">{}</strong>"#,
        escape(&format::month_heading(first))
    );
    for (delta, icon) in [(-1, Icon::ChevronLeft), (1, Icon::ChevronRight)] {
        out.push_str(r#"<button type="button" data-a="edit""#);
        ctx.write_key_attr(out);
        if let Ok(target) = anchor.checked_add(jiff::Span::new().months(delta)) {
            let _ = write!(
                out,
                r#" data-val="{target}" aria-label="{}""#,
                escape(&format::month_heading(target))
            );
        } else {
            out.push_str(" disabled");
        }
        let _ = write!(out, ">{}</button>", ctx.icon_svg(icon));
    }
    out.push_str("</div>");
    for weekday in week {
        let _ = write!(
            out,
            r#"<span aria-hidden="true">{}</span>"#,
            escape(&format::weekday_short(weekday))
        );
    }
    for index in 0..42_i64 {
        let shift = index - offset;
        let Ok(day) = first.checked_add(jiff::Span::new().days(shift)) else {
            out.push_str("<span></span>");
            continue;
        };
        out.push_str(r#"<button type="button" class="w-mini-day" data-a="edit""#);
        ctx.write_key_attr(out);
        let tab = if day == anchor { 0 } else { -1 };
        let _ = write!(
            out,
            r#" data-val="{day}" tabindex="{tab}" aria-label="{}" aria-pressed="{}""#,
            escape(&format::day_heading(day, true)),
            selected == Some(day)
        );
        if day.month() != first.month() {
            out.push_str(" data-outside");
        }
        if day == today {
            out.push_str(r#" aria-current="date""#);
        }
        if marked.contains(&day) {
            out.push_str(" data-marked");
        }
        let _ = write!(
            out,
            "><time datetime=\"{day}\">{}</time></button>",
            day.day()
        );
    }
    out.push_str("</div>");
}

impl WebRender for DatePicker {
    fn render_web(props: DatePickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        if props.navigator {
            month_navigator(&props, tilo_ui_base::component::moment_day(&val), ctx, out);
            return;
        }
        let date_part = val.split('T').next().unwrap_or(&val);
        out.push_str("<input type=\"date\" class=\"w-input w-date-picker\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{}\"", escape(date_part));
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
    }
}

impl WebRender for TimePicker {
    fn render_web(props: TimePickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let val = ctx
            .binding_text()
            .unwrap_or_else(|| props.value.state.get());
        out.push_str("<input type=\"time\" class=\"w-input\" data-a=\"edit\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " value=\"{}\"", escape(&val));
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
    }
}

// ── Feedback & Status: EmptyState, Banner, Avatar, IconWidget, Image, Skeleton, Facts, PropertyList ──

impl WebRender for EmptyState {
    fn render_web(props: EmptyStateProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let mut cls = String::from("w-empty");
        if props.introduction {
            cls.push_str(" inline introduction");
        } else if props.inline {
            cls.push_str(" inline");
        }
        if props.error {
            cls.push_str(" error");
        }
        let _ = write!(out, "<div class=\"{cls}\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(icon) = props.icon {
            out.push_str("<div class=\"w-empty-icon\">");
            out.push_str(&ctx.icon_svg(icon));
            out.push_str("</div>");
        }
        let _ = write!(
            out,
            "<div class=\"w-empty-title\">{}</div>",
            escape(&props.title)
        );
        if let Some(msg) = props.message.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-empty-msg\">{}</div>", escape(msg));
        }
        if let Some(act) = props.action.as_deref().filter(|s| !s.is_empty())
            && ctx.has_event("act")
        {
            out.push_str("<button type=\"button\" class=\"w-btn primary\"");
            ctx.write_event_attrs("act", out);
            let _ = write!(out, ">{}</button>", escape(act));
        }
        if let Some(hint) = props.hint.as_deref().filter(|s| !s.is_empty()) {
            if ctx.has_event("hint_act") {
                out.push_str("<button type=\"button\" class=\"w-empty-hint w-btn plain\"");
                ctx.write_event_attrs("hint_act", out);
                let _ = write!(out, ">{}</button>", escape(hint));
            } else {
                let _ = write!(out, "<div class=\"w-empty-hint\">{}</div>", escape(hint));
            }
        }
        out.push_str("</div>");
    }
}

impl WebRender for Banner {
    fn render_web(props: BannerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let kind = props.kind.unwrap_or(BannerKind::Neutral);
        let (tone, role) = match kind {
            BannerKind::Success => ("success", "status"),
            BannerKind::Warning => ("warning", "alert"),
            BannerKind::Error => ("danger", "alert"),
            BannerKind::Neutral => ("neutral", "status"),
            BannerKind::Info => ("info", "status"),
        };
        let bare = if props.bare { " bare" } else { "" };
        let _ = write!(
            out,
            "<div class=\"w-banner tone-{tone}{bare}\" role=\"{role}\""
        );
        if props.in_place {
            out.push_str(" data-in-place");
        }
        ctx.write_key_attr(out);
        out.push('>');
        out.push_str(&ctx.icon_svg(props.icon.unwrap_or_else(|| kind.default_icon())));
        out.push_str("<div class=\"w-banner-body\">");
        if let Some(source) = props.source.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<div class=\"w-banner-source\">{}</div>",
                escape(source)
            );
        }
        let _ = write!(
            out,
            "<div class=\"w-banner-title\">{}</div>",
            escape(&props.title)
        );
        if let Some(msg) = props.message.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-banner-msg\">{}</div>", escape(msg));
        }
        out.push_str("</div>");
        for (label, event, style) in [
            (props.secondary_action, "secondary_act", "plain"),
            (props.action, "act", "secondary"),
        ] {
            if let Some(label) = label.filter(|s| !s.is_empty())
                && ctx.has_event(event)
            {
                let _ = write!(out, "<button type=\"button\" class=\"w-btn {style} small\"");
                ctx.write_event_attrs(event, out);
                let _ = write!(out, ">{}</button>", escape(&label));
            }
        }
        if ctx.has_event("dismiss") {
            out.push_str(
                "<button type=\"button\" class=\"w-btn plain icon-only\" aria-label=\"Dismiss\"",
            );
            ctx.write_event_attrs("dismiss", out);
            let _ = write!(
                out,
                ">{}</button>",
                ctx.icon_svg(tilo_ui_base::icons::Icon::X)
            );
        }
        out.push_str("</div>");
    }
}

// Local pictures share one decode and fallback path in the browser. The
// address identifies a change to the image, never a request to fetch a URL.
fn local_picture(out: &mut String, src: Option<&str>) {
    if let Some(src) = src.filter(|src| src.starts_with("data:image/")) {
        let _ = write!(
            out,
            r#"<img class="w-portrait" alt="" decoding="async" loading="lazy" src="{}">"#,
            escape(src)
        );
    } else if let Some(hash) = src.and_then(|src| src.strip_prefix("tilo-blob://")) {
        let _ = write!(
            out,
            r#"<img class="w-portrait" alt="" decoding="async" data-portrait="{}">"#,
            escape(hash)
        );
    }
}

impl WebRender for Avatar {
    fn render_web(props: AvatarProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        use crate::widget::color_swatch::swatch_css_color;
        use tilo_ui_base::widget::avatar_face::{AvatarFace, initial_ink};
        let (name, identity) = props.name_and_identity();
        let mut face = match &props.who {
            Some(who) => AvatarFace::of(who),
            None => AvatarFace::new(&name, &identity),
        };
        let colour = props
            .colour
            .as_deref()
            .and_then(crate::widget::avatar::colour_of);
        if let Some(colour) = colour {
            face = face.presence(colour);
        }
        if let Some(glyph) = props.glyph {
            face = face.glyph(glyph).neutral();
        }
        let status = props
            .status
            .as_deref()
            .and_then(crate::widget::avatar::status_of);
        let theme = ctx.theme();
        let side = props.size.side(theme);
        let fill = face.colour(theme);
        let ink = initial_ink(fill, theme);
        let sq = if props.square || props.glyph.is_some() {
            " square"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<span class="w-avatar{sq}" style="--face-side:{side}px;--face-fill:{};--face-ink:{}"#,
            swatch_css_color(fill),
            swatch_css_color(ink)
        );
        let ring = props.ring && colour.is_some() && sq.is_empty();
        if ring || props.call || status.is_some() {
            let _ = write!(
                out,
                ";--face-ring:{}",
                swatch_css_color(face.ring_colour(theme))
            );
        }
        out.push('"');
        ctx.write_key_attr(out);
        if props.placeholder {
            out.push_str(r#" aria-hidden="true" data-placeholder></span>"#);
            return;
        }
        if props.call {
            out.push_str(" data-call");
        }
        if ring {
            out.push_str(" data-ring");
        }
        let mut label = escape(&name);
        if let Some(status) = status {
            let _ = write!(out, r#" data-status="{}""#, status.spoken());
            if !label.is_empty() {
                label.push_str(", ");
            }
            label.push_str(status.spoken());
        }
        if !label.is_empty() {
            let _ = write!(out, r#" role="img" title="{label}" aria-label="{label}""#);
        }
        out.push('>');
        // Imported contact cards can name tracking URLs. Only decode embedded
        // pictures here. The page resolves local content by control key.
        local_picture(out, props.portrait());
        if let Some(icon) = props.glyph {
            out.push_str(&ctx.icon_svg(icon));
        } else {
            let letters = face.initials();
            if letters.is_empty() {
                out.push_str(&ctx.icon_svg(tilo_ui_base::icons::Icon::User));
            } else {
                out.push_str(&escape(&letters));
            }
        }
        out.push_str("</span>");
    }
}

impl WebRender for IconWidget {
    fn render_web(props: IconProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let tone = match props.tone {
            Some(tone) => tone_cls(tone),
            None if props.accent => "tone-accent",
            None if props.secondary => "secondary",
            None => "",
        };
        let icon = props.glyph();
        let size = props.size.unwrap_or_default();
        let preview = matches!(
            size,
            crate::widget::IconSize::Preview | crate::widget::IconSize::Thumbnail
        ) || props.file_name.is_some();
        let scale = match size {
            crate::widget::IconSize::Small => "small",
            crate::widget::IconSize::Regular => "regular",
            crate::widget::IconSize::Large => "large",
            crate::widget::IconSize::Preview => "preview",
            crate::widget::IconSize::Thumbnail => "thumbnail",
        };
        let tile = if props.tile {
            " app-tile"
        } else if preview {
            " file-preview"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<span class="w-icon {tone}{tile}" data-icon-size="{scale}""#
        );
        if props.tile || matches!(props.tone, Some(Tone::Presence(_))) {
            out.push_str(" style=\"");
            if props.tile {
                tilo_ui_base::icons::tile::write_stops(out, icon.name());
            }
            if let Some(Tone::Presence(hue)) = props.tone {
                let _ = write!(out, "color:var(--tilo-presence-{});", hue.slot());
            }
            out.push('"');
        } else if tone.is_empty() && !preview && size != crate::widget::IconSize::Small {
            write_mark_ink(out, icon, ctx);
        }
        ctx.write_key_attr(out);
        if let Some(desc) = props.description.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, " role=\"img\" aria-label=\"{}\"", escape(desc));
        }
        out.push('>');
        if props.tile {
            tilo_ui_base::icons::tile::write_svg_with_time(
                out,
                icon,
                props.calendar_day,
                props.clock_minute,
            );
        } else if preview {
            tilo_ui_base::icons::tile::preview::write_svg(out, icon);
        }
        out.push_str(&ctx.icon_svg(icon));
        tilo_ui_controls::write_icon_badge(props.count, props.dot, props.alert, out);
        out.push_str("</span>");
    }
}

fn web_image(src: &str) -> bool {
    src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:image/")
}

impl WebRender for Image {
    fn render_web(props: ImageProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let alt = props.alt.as_deref().unwrap_or("");
        let src = props.src.as_str();
        if web_image(src) {
            let _ = write!(
                out,
                "<img class=\"w-image\" src=\"{}\" alt=\"{}\" loading=\"lazy\" decoding=\"async\"",
                escape(src),
                escape(alt)
            );
            ctx.write_key_attr(out);
            out.push('>');
        } else if src.starts_with("tilo-blob://") {
            use crate::widget::ImageFit;
            out.push_str(r#"<span class="w-image w-kept-image""#);
            ctx.write_key_attr(out);
            match props.fit.unwrap_or(ImageFit::Contain) {
                ImageFit::Fill => out.push_str(r#" data-fit="fill""#),
                ImageFit::Cover => out.push_str(r#" data-fit="cover""#),
                ImageFit::Actual => out.push_str(r#" data-fit="actual""#),
                ImageFit::Contain => {}
            }
            if alt.is_empty() {
                out.push_str(r#" aria-hidden="true""#);
            } else {
                let _ = write!(out, r#" role="img" aria-label="{}""#, escape(alt));
            }
            out.push('>');
            let icon = tilo_ui_base::icons::icon_for_path(std::path::Path::new(alt), false);
            tilo_ui_base::icons::tile::preview::write_svg(out, icon);
            out.push_str(&ctx.icon_svg(icon));
            local_picture(out, Some(src));
            out.push_str("</span>");
        } else {
            out.push_str("<div class=\"w-image-placeholder\" role=\"img\"");
            ctx.write_key_attr(out);
            let _ = write!(out, " aria-label=\"{}\">{}</div>", escape(alt), escape(alt));
        }
    }
}

impl WebRender for Skeleton {
    fn render_web(props: SkeletonProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if matches!(props.shape, Some(crate::widget::SkeletonForm::Page)) {
            out.push_str("<div class=\"w-skeleton w-skeleton-page\" aria-hidden=\"true\"");
            ctx.write_key_attr(out);
            out.push('>');
            for width in crate::widget::skeleton::PAGE_WIDTHS {
                let _ = write!(
                    out,
                    "<div class=\"w-skeleton-line\" style=\"width:{width}%\"></div>"
                );
            }
            out.push_str("</div>");
            return;
        }
        let lines = props.lines.unwrap_or(1).clamp(1, 10);
        out.push_str("<div class=\"w-skeleton\" aria-hidden=\"true\"");
        ctx.write_key_attr(out);
        out.push('>');
        for _ in 0..lines {
            out.push_str("<div class=\"w-skeleton-line\"></div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for Facts {
    fn render_web(_props: FactsProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<ul class=\"w-facts\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("facts") {
            ctx.render_part("facts", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</ul>");
    }
}

impl WebRender for PropertyList {
    fn render_web(props: PropertyListProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let striped = if props.striped { " striped" } else { "" };
        let _ = write!(out, "<dl class=\"w-props{striped}\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("properties") {
            ctx.render_part("properties", out);
        } else {
            for p in &props.properties {
                tilo_ui_base::page_css::write_property(
                    out,
                    &p.label,
                    &p.value,
                    p.copyable && !p.secret,
                );
            }
        }
        out.push_str("</dl>");
    }
}

impl WebRender for StatusLine {
    fn render_web(props: StatusLineProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-status-line\"");
        ctx.write_key_attr(out);
        let _ = write!(out, ">{}</div>", escape(&props.text));
    }
}

impl WebRender for ObjectHeader {
    fn render_web(props: ObjectHeaderProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<header class=\"w-obj-header\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(icon) = props.icon {
            out.push_str(&ctx.icon_svg(icon));
        }
        out.push_str("<div>");
        let _ = write!(
            out,
            "<h2 class=\"w-text role-heading\">{}</h2>",
            escape(&props.title)
        );
        if let Some(cap) = props.caption.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-text secondary\">{}</div>", escape(cap));
        }
        out.push_str("</div></header>");
    }
}

impl WebRender for TextStack {
    fn render_web(props: TextStackProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let dense = if props.dense { " dense" } else { "" };
        let _ = write!(out, "<div class=\"w-text-stack{dense}\"");
        ctx.write_key_attr(out);
        out.push('>');
        let _ = write!(
            out,
            "<div class=\"w-row-title\">{}</div>",
            escape(&props.title)
        );
        if let Some(s) = props.secondary.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-row-sub\">{}</div>", escape(s));
        }
        if let Some(t) = props.tertiary.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-row-note\">{}</div>", escape(t));
        }
        out.push_str("</div>");
    }
}

// ── Overlays, Toolbars, Specialized Widgets ─────────────────────────────────

impl WebRender for DeclaredModal {
    fn render_web(props: ModalProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if !props.open {
            return;
        }
        out.push_str("<div class=\"w-modal-backdrop\"><div class=\"w-modal\" role=\"dialog\" aria-modal=\"true\"");
        ctx.write_key_attr(out);
        let _ = write!(out, " aria-label=\"{}\">", escape(&props.title));
        let _ = write!(
            out,
            "<h2 class=\"w-modal-title\">{}</h2>",
            escape(&props.title)
        );
        if let Some(d) = props.description.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<p class=\"w-modal-desc\">{}</p>", escape(d));
        }
        if ctx.has_part("body") {
            out.push_str("<div class=\"w-modal-body\">");
            ctx.render_part("body", out);
            out.push_str("</div>");
        }
        out.push_str("<div class=\"w-modal-actions\">");
        if let Some(s) = props.secondary.as_deref().filter(|s| !s.is_empty()) {
            out.push_str("<button type=\"button\" class=\"w-btn secondary\"");
            ctx.write_event_attrs("act_secondary", out);
            let _ = write!(out, ">{}</button>", escape(s));
        }
        if let Some(p) = props.primary.as_deref().filter(|s| !s.is_empty()) {
            let role = if props.destructive {
                "destructive"
            } else {
                "primary"
            };
            let _ = write!(out, "<button type=\"button\" class=\"w-btn {role}\"");
            ctx.write_event_attrs("act_primary", out);
            let _ = write!(out, ">{}</button>", escape(p));
        }
        out.push_str("</div></div></div>");
    }
}

impl WebRender for DeclaredPanel {
    fn render_web(props: FloatingPanelProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if props.shown == Some(false) {
            return;
        }
        out.push_str("<div class=\"w-panel\"");
        ctx.write_key_attr(out);
        if ctx.has_event("dismiss") {
            out.push_str(" data-panel-dismiss");
        }
        let width = props.width.filter(|_| !props.fill);
        let position = props.x.zip(props.y).filter(|_| props.edge.is_none());
        if props.fill {
            out.push_str(" data-fill");
        }
        if width.is_some() {
            out.push_str(" data-sized");
        }
        if position.is_some() {
            out.push_str(" data-positioned");
            if ctx.has_event("moved") {
                out.push_str(" data-movable");
            }
            if ctx.has_event("resized") {
                out.push_str(" data-resizable");
            }
        }
        if width.is_some() || position.is_some() {
            out.push_str(" style=\"");
            if let Some(width) = width {
                let _ = write!(out, "--panel-width:{width}px;");
            }
            if let Some((x, y)) = position {
                let _ = write!(out, "--panel-x:{x}px;--panel-y:{y}px");
            }
            out.push('"');
        }
        if props.fill_height {
            out.push_str(" data-fill-height");
        }
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        if ctx.has_part("header") {
            out.push_str("<div class=\"w-panel-head\">");
            ctx.render_part("header", out);
            out.push_str("</div>");
        }
        out.push_str("<div class=\"w-panel-body\">");
        ctx.render_part("body", out);
        out.push_str("</div>");
        if ctx.has_part("footer") {
            out.push_str("<div class=\"w-panel-foot\">");
            ctx.render_part("footer", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for DeclaredPopover {
    fn render_web(props: PopoverProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-popover-wrap\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("anchor") {
            ctx.render_part("anchor", out);
        }
        if props.open {
            out.push_str("<div class=\"w-popover-body\">");
            ctx.render_part("content", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for DeclaredPopoverButton {
    fn render_web(
        props: <Self as tilo_ui_base::component::Described>::Props,
        ctx: &mut WebRenderCtx<'_>,
        out: &mut String,
    ) {
        let key = ctx.key().to_owned();
        let open = ctx.is_menu_open(&key);
        let role = tilo_ui_controls::button_role_class(props.role, props.icon_only);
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
            "<button type=\"button\" class=\"w-btn {role}{icon_only_cls}\" data-a=\"menu_toggle\" data-k=\"{}\" aria-haspopup=\"dialog\" aria-expanded=\"{open}\"",
            escape(&key)
        );
        if !props.icon_only
            && props.role == Some(tilo_ui_controls::widget::ButtonRole::Bar)
            && let Some(icon) = props.icon
        {
            write_mark_ink(out, icon, ctx);
        }
        if !props.label.is_empty() {
            let label = escape(&props.label);
            if props.icon_only {
                let _ = write!(out, " aria-label=\"{label}\"");
            }
            let _ = write!(out, " title=\"{label}\"");
        }
        out.push('>');
        if let Some(icon) = props.icon {
            out.push_str(&ctx.icon_svg(icon));
        }
        if !props.icon_only && !props.label.is_empty() {
            let _ = write!(out, "<span>{}</span>", escape(&props.label));
        }
        out.push_str("</button>");
        if open {
            let side = match props.side {
                Some(tilo_ui_controls::widget::PopoverSide::Above) => "above",
                Some(tilo_ui_controls::widget::PopoverSide::Left) => "left",
                Some(tilo_ui_controls::widget::PopoverSide::Right) => "right",
                Some(tilo_ui_controls::widget::PopoverSide::Below) | None => "below",
            };
            let align = if props.trailing {
                " data-align=\"trailing\""
            } else {
                ""
            };
            let _ = write!(
                out,
                "<div class=\"w-popover-body\" data-side=\"{side}\"{align}>"
            );
            ctx.render_part("content", out);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for Toolbar {
    fn render_web(props: ToolbarProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let dir = if props.vertical { " vertical" } else { "" };
        let _ = write!(out, "<div class=\"w-toolbar{dir}\" role=\"toolbar\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("items") {
            ctx.render_part("items", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for Stepper {
    fn render_web(props: StepperProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let cur = props.current.unwrap_or(0);
        out.push_str("<ol class=\"w-stepper\"");
        ctx.write_key_attr(out);
        out.push('>');
        for (i, step) in props.steps.iter().enumerate() {
            let cls = match i64::try_from(i).unwrap_or(i64::MAX).cmp(&cur) {
                std::cmp::Ordering::Less => "w-step done",
                std::cmp::Ordering::Equal => "w-step active",
                std::cmp::Ordering::Greater => "w-step",
            };
            let _ = write!(
                out,
                "<li class=\"{cls}\"><span>{}</span></li>",
                escape(step)
            );
        }
        out.push_str("</ol>");
    }
}

impl WebRender for Sheet {
    fn render_web(mut props: SheetProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let (heading, numeric) = props.prepare_preview();
        let sel = props.selection.as_deref().unwrap_or("");
        let preview = props.preview && !props.editable;
        out.push_str("<div class=\"w-sheet\" role=\"grid\"");
        if preview {
            out.push_str(" data-preview");
        }
        if !props.editable {
            out.push_str(" aria-readonly=\"true\"");
        }
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        if !sel.is_empty() {
            let _ = write!(out, " data-selection=\"{}\"", escape(sel));
        }
        out.push('>');
        // A read-only preview has no formula input.
        if props.editable {
            let active_text = if sel.is_empty() {
                ""
            } else {
                props
                    .cells
                    .iter()
                    .find(|c| c.cell.eq_ignore_ascii_case(sel))
                    .map_or("", |c| c.text.as_str())
            };
            let _ = write!(
                out,
                "<div class=\"w-sheet-bar\"><span class=\"w-sheet-addr numeric\">{}</span>\
             <span class=\"w-sheet-formula\">{}</span></div>",
                escape(if sel.is_empty() { "A1" } else { sel }),
                escape(active_text)
            );
        }
        // Index once instead of searching every cell for every visible address.
        let mut cells = std::collections::HashMap::new();
        for cell in &props.cells {
            cells.entry(cell.cell.to_ascii_uppercase()).or_insert(cell);
        }
        let selectable = ctx.has_event("select");
        let rows = props.rows.clamp(1, 60) as usize;
        let cols = props.columns.clamp(1, 26) as usize;
        out.push_str("<div class=\"w-sheet-scroll\"><table class=\"w-sheet-table\">");
        if !preview {
            out.push_str("<thead><tr><th class=\"w-sheet-corner\"></th>");
            for c in 0..cols {
                let col_letter = char::from(b'A' + (c as u8 % 26));
                let _ = write!(out, "<th scope=\"col\">{col_letter}</th>");
            }
            out.push_str("</tr></thead>");
        }
        out.push_str("<tbody>");
        for r in 0..rows {
            if preview {
                out.push_str("<tr>");
            } else {
                let _ = write!(
                    out,
                    "<tr><th scope=\"row\" class=\"w-sheet-rowhdr\">{}</th>",
                    r + 1
                );
            }
            for c in 0..cols {
                let col_letter = char::from(b'A' + (c as u8 % 26));
                let addr = format!("{col_letter}{}", r + 1);
                let cell = cells.get(&addr);
                let mut cls = String::from("w-sheet-cell");
                if !sel.is_empty() && sel.eq_ignore_ascii_case(&addr) {
                    cls.push_str(" selected");
                }
                if props.found.iter().any(|f| f.eq_ignore_ascii_case(&addr)) {
                    cls.push_str(" found");
                }
                if props
                    .commented
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(&addr))
                {
                    cls.push_str(" commented");
                }
                if let Some(cell) = cell {
                    if cell.bold {
                        cls.push_str(" bold");
                    }
                    if numeric & (1 << c) != 0
                        || matches!(cell.kind, crate::widget::sheet::CellKind::Number)
                    {
                        cls.push_str(" num");
                    }
                }
                let text = cell.map(|c| c.text.as_str()).unwrap_or("");
                let tag = if heading && r == 0 { "th" } else { "td" };
                let _ = write!(out, "<{tag} class=\"{cls}\" data-cell=\"{addr}\"");
                if heading && r == 0 {
                    out.push_str(r#" scope="col""#);
                }
                if selectable {
                    let _ = write!(
                        out,
                        " data-a=\"fire\" data-ev=\"select\" data-k=\"{}\" data-val=\"{addr}\"",
                        escape(ctx.key())
                    );
                }
                let _ = write!(out, ">{}</{tag}>", escape(text));
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div></div>");
    }
}

impl WebRender for Terminal {
    fn render_web(props: TerminalProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.as_deref().unwrap_or("Terminal");
        let _ = write!(
            out,
            "<div class=\"w-terminal\" role=\"region\" aria-label=\"{}\" data-terminal-session=\"{}\"",
            escape(label),
            escape(&props.session)
        );
        ctx.write_key_attr(out);
        out.push('>');
        let _ = write!(
            out,
            "<div class=\"w-terminal-bar\"><span class=\"w-terminal-dot\"></span>\
             <span class=\"w-terminal-title\">{}</span>\
             <span class=\"w-terminal-meta numeric\">{}</span></div>\
             <div class=\"w-terminal-screen\" tabindex=\"0\" role=\"textbox\" aria-multiline=\"true\" aria-label=\"{}\">\
             <pre class=\"w-terminal-grid\"><code><span class=\"w-term-prompt\">~ $</span> <span class=\"w-term-cursor\"> </span></code></pre>\
             </div></div>",
            escape(label),
            escape(if props.session.is_empty() {
                "local"
            } else {
                &props.session
            }),
            escape(label)
        );
    }
}

fn media_art(
    ctx: &WebRenderCtx<'_>,
    out: &mut String,
    src: Option<&str>,
    icon: Option<tilo_ui_base::icons::Icon>,
    title: &str,
    aspect: tilo_ui_base::widget::MediaAspect,
    author: Option<&str>,
) {
    use tilo_ui_base::widget::MediaAspect;
    let shape = match aspect {
        MediaAspect::Portrait => " portrait",
        MediaAspect::Circle => " circle",
        _ => "",
    };
    let _ = write!(
        out,
        r#"<span class="w-media-art{shape}" style="aspect-ratio:{}" aria-hidden="true">"#,
        aspect.ratio()
    );
    if let Some(icon) = icon {
        out.push_str(&ctx.icon_svg(icon));
    } else if aspect == MediaAspect::Portrait && !title.is_empty() {
        crate::widget::media_card::binding::write_jacket(out, ctx.theme(), title, author);
    } else if !title.is_empty() {
        let _ = write!(
            out,
            r#"<span class="w-media-monogram"><span>{}</span></span>"#,
            escape(&initials(title))
        );
    } else {
        out.push_str(&ctx.icon_svg(tilo_ui_base::icons::Icon::Image));
    }
    if let Some(src) = src.filter(|src| web_image(src)) {
        let portrait = if aspect == MediaAspect::Portrait {
            r#" class="w-portrait""#
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<img{portrait} src="{}" alt="" loading="lazy" decoding="async">"#,
            escape(src)
        );
    }
    out.push_str("</span>");
}

fn transport_slider(
    ctx: &WebRenderCtx<'_>,
    out: &mut String,
    event: &str,
    label: &str,
    share: f64,
    disabled: bool,
) {
    let value = share.clamp(0.0, 1.0);
    let _ = write!(
        out,
        r#"<input class="w-slider-input" type="range" min="0" max="1" step="any" value="{value}" style="--w-pct:{:.3}%" aria-label="{}" data-a="slide" data-slide="{event}""#,
        value * 100.0,
        escape(&tilo_ui_base::i18n::widget_format(label, &[]))
    );
    ctx.write_key_attr(out);
    if disabled || !ctx.has_event(event) {
        out.push_str(" disabled");
    }
    out.push('>');
}

impl WebRender for DeclaredTransport {
    fn render_web(props: MediaTransportProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        use crate::widget::{TransportRepeat, media_transport::time};
        use tilo_ui_base::icons::Icon;
        let state = props.state();
        let button = |out: &mut String,
                      event: &str,
                      icon: Icon,
                      name: &str,
                      pressed: Option<bool>| {
            if !ctx.has_event(event) && event != "act_play_pause" {
                return;
            }
            let label = escape(&tilo_ui_base::i18n::widget_format(name, &[]));
            let style = if event == "act_play_pause" {
                "primary"
            } else {
                "plain"
            };
            let _ = write!(
                out,
                r#"<button type="button" class="w-btn {style} icon-only" title="{label}" aria-label="{label}""#
            );
            if let Some(on) = pressed {
                let _ = write!(out, r#" aria-pressed="{on}""#);
            }
            if props.idle || !ctx.has_event(event) {
                out.push_str(" disabled");
            }
            ctx.write_event_attrs(event, out);
            let _ = write!(out, ">{}</button>", ctx.icon_svg(icon));
        };
        out.push_str(r#"<div class="w-media-transport" role="group""#);
        ctx.write_key_attr(out);
        if state.controls_only {
            let _ = write!(
                out,
                r#" data-controls-only aria-label="{}""#,
                escape(&props.title)
            );
        }
        if props.panel {
            out.push_str(" data-panel");
        }
        if !props.idle
            && let Some(src) = props
                .source
                .as_deref()
                .filter(|s| s.starts_with("pkg:media/"))
        {
            let _ = write!(
                out,
                r#" data-medium="{}" data-playing="{}" data-position="{}" data-volume="{}""#,
                escape(src),
                props.playing,
                state.position_ms / 1000.0,
                state.volume
            );
            for ev in ["progress", "ended", "length", "fail"] {
                if ctx.has_event(ev) {
                    let _ = write!(out, " data-{ev}");
                }
            }
        }
        out.push_str(r#"><div class="w-track">"#);
        if !state.controls_only {
            media_art(
                ctx,
                out,
                props.art.as_ref().map(|p| p.src.as_str()),
                None,
                props.art_name.as_deref().unwrap_or(&props.title),
                tilo_ui_base::widget::MediaAspect::Square,
                None,
            );
            let _ = write!(
                out,
                r#"<div class="w-transport-info"><span class="w-row-title">{}</span>"#,
                escape(&props.title)
            );
            if let Some(s) = props.subtitle.as_deref() {
                let tone = if props.error { " tone-danger" } else { "" };
                let _ = write!(out, r#"<span class="w-row-sub{tone}">{}</span>"#, escape(s));
            }
            out.push_str("</div>");
        }
        if let Some(liked) = props.liked {
            button(
                out,
                "act_like",
                if liked {
                    Icon::HeartFilled
                } else {
                    Icon::Heart
                },
                "media-like",
                Some(liked),
            );
        }
        out.push_str(r#"</div><div class="w-playback">"#);
        if let Some(on) = props.shuffle {
            button(out, "act_shuffle", Icon::Shuffle, "media-shuffle", Some(on));
        }
        if props.can_previous != Some(false) {
            button(out, "act_previous", Icon::SkipBack, "media-previous", None);
        }
        let (icon, label) = if props.playing {
            (Icon::Pause, "media-pause")
        } else {
            (Icon::Play, "media-play")
        };
        button(out, "act_play_pause", icon, label, None);
        if props.can_next != Some(false) {
            button(out, "act_next", Icon::SkipForward, "media-next", None);
        }
        if let Some(mode) = props.repeat {
            let (icon, label) = match mode {
                TransportRepeat::One => (Icon::Repeat1, "media-repeat-one"),
                TransportRepeat::All => (Icon::Repeat, "media-repeat-all"),
                TransportRepeat::Off => (Icon::Repeat, "media-repeat"),
            };
            button(
                out,
                "act_repeat",
                icon,
                label,
                Some(mode != TransportRepeat::Off),
            );
        }
        out.push_str(r#"</div><div class="w-track-tools">"#);
        if props.lyrics.is_some() {
            button(
                out,
                "act_lyrics",
                Icon::Captions,
                "media-lyrics",
                props.lyrics,
            );
        }
        if props.queue.is_some() {
            button(
                out,
                "act_queue",
                Icon::ListMusic,
                "media-queue",
                props.queue,
            );
        }
        if let Some(volume) = props.volume {
            let (icon, label) = if volume <= 0.0 {
                (Icon::VolumeX, "media-unmute")
            } else {
                (Icon::Volume2, "media-mute")
            };
            button(out, "act_mute", icon, label, None);
            if ctx.has_event("act_volume") {
                transport_slider(ctx, out, "act_volume", "media-volume", volume, props.idle);
            }
        }
        out.push_str("</div>");
        if state.duration_ms > 0.0 || ctx.has_event("act_seek") {
            let _ = write!(
                out,
                r#"<div class="w-playhead"><span>{}</span>"#,
                time(state.position_ms)
            );
            transport_slider(
                ctx,
                out,
                "act_seek",
                "media-position",
                state.position_ms / state.duration_ms.max(1.0),
                props.idle || state.duration_ms <= 0.0,
            );
            let _ = write!(out, "<span>{}</span></div>", time(state.duration_ms));
        }
        out.push_str("</div>");
    }
}

impl WebRender for MediaCard {
    fn render_web(props: MediaCardProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let menu = ctx.has_part("menu");
        if menu {
            let _ = write!(
                out,
                r#"<div class="w-media-entry" data-ctx-menu="{}">"#,
                escape(ctx.key())
            );
        }
        let sel = if props.selected { " selected" } else { "" };
        let _ = write!(out, r#"<button type="button" class="w-media-card{sel}""#);
        ctx.write_key_attr(out);
        if ctx.has_event("activate") {
            ctx.write_event_attrs("activate", out);
        }
        if props.compact {
            out.push_str(" data-compact");
        }
        out.push('>');
        media_art(
            ctx,
            out,
            props.picture.as_ref().map(|p| p.src.as_str()),
            props.icon,
            props.title.as_deref().unwrap_or(""),
            props.aspect.unwrap_or_default(),
            Some(props.meta.first().map_or("", String::as_str)),
        );
        if let Some(progress) = props.progress {
            let share = progress.clamp(0.0, 1.0) * 100.0;
            let _ = write!(
                out,
                r#"<span class="w-media-progress" role="progressbar" aria-valuenow="{share:.0}" aria-label="{}" style="--share:{share:.3}%"></span>"#,
                escape(props.title.as_deref().unwrap_or(""))
            );
        }
        if let Some(title) = props.title.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<span class=\"w-row-title\">{}</span>", escape(title));
        }
        if !props.meta.is_empty() {
            out.push_str("<span class=\"w-row-sub\">");
            for (index, line) in props.meta.iter().enumerate() {
                if index > 0 {
                    out.push_str(" · ");
                }
                out.push_str(&escape(line));
                if index == 0 {
                    status_mark(
                        ctx,
                        out,
                        props.mark,
                        props.mark_label.as_deref(),
                        Tone::Neutral,
                    );
                }
            }
            out.push_str("</span>");
        }
        out.push_str("</button>");
        if menu {
            use tilo_ui_base::i18n::{ArgValue, widget_format};
            let key = escape(ctx.key());
            let open = ctx.is_menu_open(ctx.key());
            let label = match props.title.filter(|t| !t.is_empty()) {
                Some(title) => widget_format(
                    "window-toolbar-more-about",
                    &[("about", ArgValue::Text(title))],
                ),
                None => widget_format("window-toolbar-more", &[]),
            };
            let _ = write!(
                out,
                r#"<button type="button" class="w-media-more" data-a="menu_toggle" data-menu-toggle="{key}" data-k="{key}" aria-haspopup="menu" aria-expanded="{open}" aria-label="{}">{}</button>"#,
                escape(&label),
                ctx.icon_svg(tilo_ui_base::icons::Icon::MoreHorizontal)
            );
            if open {
                let _ = write!(
                    out,
                    r#"<div class="w-menu-popup w-ctx-popup" role="menu" data-menu-for="{key}">"#
                );
                ctx.render_part("menu", out);
                out.push_str("</div>");
            }
            out.push_str("</div>");
        }
    }
}

impl WebRender for MediaGrid {
    fn render_web(props: MediaGridProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        use crate::widget::MediaSize;
        let lines = match props.size.unwrap_or_default() {
            MediaSize::Small => 8,
            MediaSize::Regular => 11,
            MediaSize::Large => 16,
        };
        let _ = write!(
            out,
            r#"<div class="w-media-grid" style="--card-width:{lines}lh""#
        );
        ctx.write_key_attr(out);
        out.push('>');
        ctx.render_rows("items", out);
        out.push_str("</div>");
    }
}

impl WebRender for DropZone {
    fn render_web(props: DropZoneProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-dropzone w-drop-zone\" data-drop-zone=\"1\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(icon) = props.icon {
            out.push_str("<div class=\"w-dropzone-icon\">");
            out.push_str(&ctx.icon_svg(icon));
            out.push_str("</div>");
        }
        let _ = write!(
            out,
            "<div class=\"w-dropzone-title\">{}</div>",
            escape(&props.title)
        );
        if let Some(msg) = props.message.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-dropzone-msg\">{}</div>", escape(msg));
        }
        if let Some(act) = props.action.as_deref().filter(|s| !s.is_empty())
            && ctx.has_event("choose")
        {
            out.push_str("<button type=\"button\" class=\"w-btn secondary small\"");
            ctx.write_event_attrs("choose", out);
            let _ = write!(out, ">{}</button>", escape(act));
        }
        out.push_str("</div>");
    }
}

impl WebRender for DragRun {
    fn render_web(props: DragRunProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-drag-run\"");
        ctx.write_key_attr(out);
        if ctx.has_event("drop") {
            out.push_str(" data-reorder");
        }
        if matches!(props.gap, Some(tilo_ui_base::tokens::Rhythm::None)) {
            out.push_str(" data-gapless");
        }
        if matches!(props.axis, Some(crate::widget::RunAxis::Vertical)) {
            out.push_str(" data-vertical");
        }
        out.push('>');
        ctx.render_part("items", out);
        ctx.render_part("trailing", out);
        out.push_str("</div>");
    }
}

impl WebRender for DragSource {
    fn render_web(props: DragSourceProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str(
            "<div class=\"w-drag-source\" data-tilo-component=\"drag-source\" draggable=\"true\"",
        );
        ctx.write_key_attr(out);
        let res = (!props.resource.is_empty())
            .then_some(props.resource.as_str())
            .or_else(|| ctx.presented_resource());
        if let Some(r) = res {
            let _ = write!(out, " data-resource=\"{}\"", escape(r));
        }
        let title = props.title.as_deref().filter(|s| !s.is_empty()).or(res);
        if let Some(t) = title {
            let _ = write!(out, " data-title=\"{}\"", escape(t));
        }
        if ctx.has_event("activate") {
            out.push_str(" role=\"button\" tabindex=\"0\"");
            if let Some(label) = title {
                let _ = write!(out, " aria-label=\"{}\"", escape(label));
            }
            ctx.write_event_attrs("activate", out);
        }
        out.push('>');
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for DropTarget {
    fn render_web(props: DropTargetProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let fill = if props.fill_height { " fill" } else { "" };
        let _ = write!(
            out,
            "<div class=\"w-drop-target w-drop-zone{fill}\" data-drop-zone=\"1\""
        );
        ctx.write_key_attr(out);
        if !props.guide_for.is_empty() {
            let ids = serde_json::Value::from(props.guide_for).to_string();
            let _ = write!(out, " data-guide-for=\"{}\"", escape(&ids));
            if props.guide_end {
                out.push_str(" data-guide-end");
            }
        }
        if ctx.has_event("drop") {
            out.push_str(" data-drop-ev=\"drop\"");
        }
        out.push('>');
        if ctx.has_part("content") {
            ctx.render_part("content", out);
        } else {
            ctx.render_default_children(out);
        }
        out.push_str("</div>");
    }
}

impl WebRender for Backdrop {
    fn render_web(props: BackdropProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        use crate::widget::BackdropGround;
        out.push_str("<div class=\"w-backdrop\"");
        out.push_str(match props.ground.unwrap_or_default() {
            BackdropGround::Wallpaper => r#" data-ground="wallpaper""#,
            BackdropGround::Trusted => r#" data-ground="trusted""#,
            BackdropGround::Scrim => r#" data-ground="scrim""#,
            BackdropGround::SignIn => r#" data-ground="sign-in""#,
        });
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        if ctx.has_event("press") {
            ctx.write_event_attrs("press", out);
        }
        out.push_str("></div>");
    }
}

impl WebRender for CanvasPlace {
    fn render_web(props: PlaceProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<section class=\"w-canvas-place\"");
        ctx.write_key_attr(out);
        if let Some(n) = props.name.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(n));
        }
        out.push('>');
        if ctx.has_part("controls") {
            out.push_str(r#"<header class="w-place-controls""#);
            if props.carries.is_some() {
                let _ = write!(out, r#" data-carries="{}""#, escape(ctx.key()));
            }
            out.push('>');
            ctx.render_part("controls", out);
            out.push_str("</header>");
        }
        out.push_str(r#"<div class="w-place-body">"#);
        ctx.render_part("body", out);
        out.push_str("</div></section>");
    }
}

impl WebRender for BarChip {
    fn render_web(props: BarChipProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let _ = write!(out, "<button type=\"button\" class=\"w-chip tone-neutral\"");
        ctx.write_key_attr(out);
        if props.enabled && ctx.has_event("press") {
            ctx.write_event_attrs("press", out);
        }
        out.push('>');
        if let Some(icon) = props.icon {
            out.push_str(&ctx.icon_svg(icon));
        }
        if let Some(label) = props.label.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<span>{}</span>", escape(label));
        }
        out.push_str("</button>");
    }
}

impl WebRender for Charge {
    fn render_web(props: ChargeProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let bolt = if props.charging { "⚡ " } else { "" };
        let _ = write!(
            out,
            "<span class=\"w-text numeric\" data-k=\"{}\">{bolt}{}%</span>",
            escape(ctx.key()),
            props.percent
        );
    }
}

impl WebRender for ColorSwatchPicker {
    fn render_web(props: ColorSwatchPickerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        use crate::widget::color_swatch::swatch_css_color;
        out.push_str("<div class=\"w-color-picker\" role=\"group\"");
        ctx.write_key_attr(out);
        if let Some(label) = &props.label {
            let _ = write!(out, " aria-label=\"{}\"", escape(label));
        }
        out.push('>');
        for (i, (swatch, ink)) in props.samples().enumerate() {
            let selected = props.selected == i64::try_from(i).ok();
            let sel = if selected { " selected" } else { "" };
            let name = escape(&swatch.spoken_name());
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-swatch{sel}\" aria-pressed=\"{selected}\" \
                 title=\"{name}\" aria-label=\"{name}\" style=\"background:{}\" \
                 data-a=\"fire\" data-ev=\"change\" data-k=\"{}\" data-val=\"{i}\">",
                swatch_css_color(swatch.color),
                escape(ctx.key())
            );
            if let Some(ink) = ink {
                let _ = write!(
                    out,
                    "<span aria-hidden=\"true\" style=\"color:{}\">Aa</span>",
                    swatch_css_color(ink)
                );
            }
            out.push_str("</button>");
        }
        out.push_str("</div>");
    }
}

impl WebRender for CurveEditor {
    fn render_web(props: CurveEditorProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let h = if props.height > 24.0 {
            props.height
        } else {
            160.0
        };
        let w = h * 1.4;
        out.push_str("<div class=\"w-curve-editor\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        let _ = write!(
            out,
            "><svg class=\"w-curve-svg\" viewBox=\"0 0 {w:.1} {h:.1}\" height=\"{h:.0}\">\
             <line x1=\"0\" y1=\"{h:.1}\" x2=\"{w:.1}\" y2=\"0\" stroke=\"var(--tilo-border)\" stroke-dasharray=\"4 4\" stroke-width=\"1\"/>"
        );
        for g in 1..4 {
            let gx = w * (f64::from(g) / 4.0);
            let gy = h * (f64::from(g) / 4.0);
            let _ = write!(
                out,
                "<line x1=\"{gx:.1}\" y1=\"0\" x2=\"{gx:.1}\" y2=\"{h:.1}\" stroke=\"var(--tilo-border)\" stroke-opacity=\"0.4\" stroke-width=\"1\"/>\
                 <line x1=\"0\" y1=\"{gy:.1}\" x2=\"{w:.1}\" y2=\"{gy:.1}\" stroke=\"var(--tilo-border)\" stroke-opacity=\"0.4\" stroke-width=\"1\"/>"
            );
        }
        let pts: Vec<(f64, f64)> = if props.points.len() >= 4 {
            props
                .points
                .chunks_exact(2)
                .map(|p| (p[0].clamp(0.0, 1.0) * w, (1.0 - p[1].clamp(0.0, 1.0)) * h))
                .collect()
        } else {
            vec![(0.0, h), (w, 0.0)]
        };
        let mut d = String::new();
        for (i, (px, py)) in pts.iter().enumerate() {
            let cmd = if i == 0 { "M" } else { "L" };
            let _ = write!(d, "{cmd}{px:.1} {py:.1} ");
        }
        let _ = write!(
            out,
            "<path d=\"{}\" fill=\"none\" stroke=\"var(--tilo-accent)\" stroke-width=\"2.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
            d.trim_end()
        );
        for (i, (px, py)) in pts.iter().enumerate() {
            let _ = write!(
                out,
                "<circle class=\"w-curve-pt\" cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"4.5\" fill=\"var(--tilo-ground)\" stroke=\"var(--tilo-accent)\" stroke-width=\"2\" data-idx=\"{i}\"/>"
            );
        }
        out.push_str("</svg></div>");
    }
}

impl WebRender for ControlHints {
    fn render_web(_props: ControlHintsProps, _ctx: &mut WebRenderCtx<'_>, _out: &mut String) {}
}

impl WebRender for ChangeMark {
    fn render_web(props: ChangeMarkProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let catch_up = props.window && ctx.has_part("content");
        let (label, people) = if props.window {
            let Some(pill) = props.label_and_faces() else {
                return;
            };
            pill
        } else {
            let Some(mark) = props.row() else { return };
            let label = if mark.said.is_empty() {
                mark.spoken
            } else {
                mark.said
            };
            (label, vec![mark.by])
        };
        let label = escape(&label);
        let open = catch_up && ctx.is_menu_open(ctx.key());
        if catch_up {
            let state = if open { " open" } else { "" };
            let _ = write!(out, r#"<div class="w-menu-wrap w-catch-up{state}""#);
            ctx.write_key_attr(out);
            out.push('>');
        }
        let interactive = catch_up || ctx.has_event("activate");
        out.push_str(if interactive {
            r#"<button type="button""#
        } else {
            "<span"
        });
        let _ = write!(
            out,
            r#" class="w-change-mark" title="{label}" aria-label="{label}""#
        );
        if catch_up {
            let _ = write!(
                out,
                r#" data-a="menu_toggle" data-k="{}" aria-haspopup="dialog" aria-expanded="{open}""#,
                escape(ctx.key())
            );
        } else if interactive {
            ctx.write_event_attrs("activate", out);
        } else {
            ctx.write_key_attr(out);
        }
        out.push_str(r#"><span class="w-faces" aria-hidden="true">"#);
        for person in people.iter().take(3) {
            let _ = write!(
                out,
                r#"<span class="w-face" style="background:var(--tilo-presence-{},var(--tilo-accent))">{}</span>"#,
                person.hue.slot(),
                escape(&initials(&person.name))
            );
        }
        let _ = write!(out, r#"</span><span class="w-change-label">{label}</span>"#);
        out.push_str(if interactive { "</button>" } else { "</span>" });
        if open {
            let title = tilo_ui_base::i18n::widget_format("change-catch-up", &[]);
            let _ = write!(
                out,
                r#"<div class="w-popover-body" role="dialog" aria-label="{}" data-side="below" data-align="trailing">"#,
                escape(&title)
            );
            ctx.render_part("content", out);
            out.push_str("</div>");
        }
        if catch_up {
            out.push_str("</div>");
        }
    }
}

impl WebRender for EmojiPane {
    fn render_web(props: EmojiPaneProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if !props.open {
            return;
        }
        use tilo_ui_base::emoji_catalogue::{emoji_name, picker_choices};
        let query = props.query.as_deref().unwrap_or_default();
        out.push_str("<div class=\"w-emoji-pane\" role=\"dialog\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push_str("><div class=\"w-emoji-grid\">");
        for glyph in picker_choices(query, None, 0) {
            let title = escape(&emoji_name(glyph));
            let glyph = escape(glyph);
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-emoji-btn\" title=\"{title}\" aria-label=\"{title}\" \
                 data-a=\"fire\" data-ev=\"pick\" data-k=\"{}\" data-val=\"{glyph}\">{glyph}</button>",
                escape(ctx.key())
            );
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for CropEditor {
    fn render_web(props: ImageCropEditorProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let l = props.left.clamp(0.0, 1.0) * 100.0;
        let t = props.top.clamp(0.0, 1.0) * 100.0;
        let r = props.right.clamp(0.0, 1.0) * 100.0;
        let b = props.bottom.clamp(0.0, 1.0) * 100.0;
        let w = (r - l).max(4.0);
        let h = (b - t).max(4.0);
        let aspect = props
            .aspect
            .filter(|a| a.is_finite() && *a > 0.1)
            .map(|a| format!(" style=\"aspect-ratio:{a:.4}\""))
            .unwrap_or_default();
        let _ = write!(
            out,
            "<div class=\"w-crop-editor\"{aspect} role=\"region\" aria-label=\"Image crop\""
        );
        ctx.write_key_attr(out);
        out.push('>');
        if props.image.src.starts_with("http")
            || props.image.src.starts_with("data:image/")
            || props.image.src.starts_with('/')
        {
            let _ = write!(
                out,
                "<img class=\"w-crop-img\" src=\"{}\" alt=\"Crop preview\">",
                escape(&props.image.src)
            );
        }
        let _ = write!(
            out,
            "<div class=\"w-crop-box\" style=\"left:{l:.2}%;top:{t:.2}%;width:{w:.2}%;height:{h:.2}%\">\
             <span class=\"w-crop-handle nw\"></span><span class=\"w-crop-handle ne\"></span>\
             <span class=\"w-crop-handle sw\"></span><span class=\"w-crop-handle se\"></span>\
             </div></div>"
        );
    }
}

impl WebRender for DeclaredInputHint {
    fn render_web(props: InputHintProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<span class=\"w-input-hint\"");
        ctx.write_key_attr(out);
        out.push('>');
        for k in &props.keys {
            let _ = write!(out, "<kbd class=\"w-kbd\">{}</kbd>", escape(k));
        }
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, "<span>{}</span>", escape(l));
        }
        out.push_str("</span>");
    }
}

impl WebRender for KeyHints {
    fn render_web(props: KeyHintsProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str(r#"<div class="w-key-hints" role="list""#);
        ctx.write_key_attr(out);
        out.push('>');
        // KeyHint is a typed part. Its keys and label are properties, not child views.
        for hint in props.hints {
            let hint =
                crate::widget::KeyHint::new(hint.keys.iter().map(String::as_str), hint.label);
            out.push_str(r#"<div role="listitem">"#);
            for key in hint.keys {
                let _ = write!(out, r#"<kbd class="w-kbd">{}</kbd> "#, escape(&key));
            }
            let _ = write!(out, "<span>{}</span></div>", escape(&hint.label));
        }
        out.push_str("</div>");
    }
}

impl WebRender for PaintSurface {
    fn render_web(props: PaintSurfaceProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let _ = write!(
            out,
            "<canvas class=\"w-canvas w-paint-surface\" width=\"{:.0}\" height=\"{:.0}\"",
            props.width.clamp(160.0, 1920.0),
            props.height.clamp(120.0, 1080.0)
        );
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push_str("></canvas>");
    }
}

impl WebRender for QrWidget {
    fn render_web(props: QrProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let alt = props.alt.as_deref().unwrap_or("QR code");
        let _ = write!(
            out,
            "<div class=\"w-qr\" role=\"img\" aria-label=\"{}\"",
            escape(alt)
        );
        ctx.write_key_attr(out);
        out.push('>');
        if props.secret {
            out.push_str("<span class=\"w-text secondary\">QR hidden</span>");
        } else {
            out.push_str(
                "<svg width=\"120\" height=\"120\" viewBox=\"0 0 21 21\" aria-hidden=\"true\">\
                 <rect width=\"21\" height=\"21\" fill=\"#fff\"/>\
                 <rect x=\"1\" y=\"1\" width=\"5\" height=\"5\" fill=\"#000\"/><rect x=\"2\" y=\"2\" width=\"3\" height=\"3\" fill=\"#fff\"/><rect x=\"3\" y=\"3\" width=\"1\" height=\"1\" fill=\"#000\"/>\
                 <rect x=\"15\" y=\"1\" width=\"5\" height=\"5\" fill=\"#000\"/><rect x=\"16\" y=\"2\" width=\"3\" height=\"3\" fill=\"#fff\"/><rect x=\"17\" y=\"3\" width=\"1\" height=\"1\" fill=\"#000\"/>\
                 <rect x=\"1\" y=\"15\" width=\"5\" height=\"5\" fill=\"#000\"/><rect x=\"2\" y=\"16\" width=\"3\" height=\"3\" fill=\"#fff\"/><rect x=\"3\" y=\"17\" width=\"1\" height=\"1\" fill=\"#000\"/></svg>",
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for Readout {
    fn render_web(props: ReadoutProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        if !props.visible {
            return;
        }
        out.push_str("<span class=\"w-readout\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(icon) = props.glyph {
            out.push_str(&ctx.icon_svg(icon));
        }
        let val = props.value.as_deref().unwrap_or(&props.name);
        let _ = write!(
            out,
            "<span class=\"w-text numeric\">{}</span></span>",
            escape(val)
        );
    }
}

impl WebRender for SignalMeter {
    fn render_web(props: SignalMeterProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let bars = match props.level {
            crate::widget::SignalLevel::Unknown => 0,
            crate::widget::SignalLevel::Weak => 1,
            crate::widget::SignalLevel::Fair => 2,
            crate::widget::SignalLevel::Good => 3,
            crate::widget::SignalLevel::Strong => 4,
        };
        out.push_str("<span class=\"w-signal\" role=\"img\" aria-label=\"Signal\"");
        ctx.write_key_attr(out);
        out.push('>');
        for i in 1..=4 {
            let on = if i <= bars { " on" } else { "" };
            let h = i * 3 + 2;
            let _ = write!(
                out,
                "<span class=\"w-signal-bar{on}\" style=\"height:{h}px\"></span>"
            );
        }
        out.push_str("</span>");
    }
}

impl WebRender for StrokePreview {
    fn render_web(props: StrokePreviewProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let _ = write!(
            out,
            "<span class=\"w-stroke-preview\" style=\"background:{}\" data-k=\"{}\"></span>",
            escape(&props.colour),
            escape(ctx.key())
        );
    }
}

impl WebRender for SectionDivider {
    fn render_web(props: SectionDividerProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let label = props.label.unwrap_or_else(|| props.tone.said_by_default());
        out.push_str("<div class=\"w-section-divider\" role=\"separator\"");
        if props.tone == crate::widget::section_divider::DividerTone::Accent {
            out.push_str(" data-tone=\"accent\"");
        }
        ctx.write_key_attr(out);
        let _ = write!(out, "><span>{}</span></div>", escape(&label));
    }
}

impl WebRender for WindowWell {
    fn render_web(props: WindowWellProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let _ = write!(
            out,
            "<div class=\"w-window-well\" data-place=\"{0}\" data-well=\"{0}\"",
            escape(&props.place)
        );
        ctx.write_key_attr(out);
        out.push_str("></div>");
    }
}
