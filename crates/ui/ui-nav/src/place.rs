//! The layout policy the host runs: where each built part stands, and how
//! each header row fits its title, leading buttons and actions.

use std::rc::Rc;

use taffy::Size;
use vello::kurbo::Rect;

use super::band::{self, plan};
use super::status_action::place_status_action;
use super::{Column, Inputs, NavGeometry, Part, at_mut};
use tilo_ui_base::widget::WidgetLayoutError;
use tilo_ui_base::{num::f32_of_f64, num::f64_of_usize};
use tilo_ui_base::{widget::manual::ManualContext, widget::manual::MeasureConstraint};

/// Whether what a row's actions take stands wider than the room it has, past half a point of
/// rounding.
fn wider_than_room(total: f64, room: f64) -> bool {
    total > room + 0.5
}

/// The layout policy the host runs: place every built part at the rect the
/// plan gives it, and lay each header row out from what its parts measure.
pub(super) fn place_parts(
    inputs: &Inputs,
    ctx: &mut ManualContext<'_>,
) -> Result<Size<f32>, WidgetLayoutError> {
    let size = ctx.available();
    band::measure_band(inputs, ctx, f64::from(size.width))?;
    let g = plan(inputs, f64::from(size.width), f64::from(size.height));
    let mut placed: Vec<Option<Rect>> = vec![None; inputs.parts.len()];
    for (index, part) in inputs.parts.iter().enumerate() {
        let rect = match part {
            Part::Body(column) => Some(g.body(*column)),
            Part::Rail => Some(g.rail),
            Part::Band => Some(g.band),
            Part::Filter => Some(g.filter),
            Part::Toggle => Some(bar_control(ctx, index, g.toggle)?),
            Part::Back => Some(bar_control(ctx, index, g.back)?),
            Part::InspectorToggle => Some(bar_control(ctx, index, g.inspector_toggle)?),
            Part::History(_) => Some(bar_control(ctx, index, g.history)?),
            Part::Controls => {
                let band = g.controls;
                if band.width() <= 0.0 {
                    Some(Rect::ZERO)
                } else {
                    let measured = measure(ctx, index, Some(band.width()))?;
                    let w = if measured.0 > 0.0 {
                        measured.0.min(band.width())
                    } else {
                        band.width()
                    };
                    let h = if measured.1 > 0.0 {
                        measured.1.min(band.height())
                    } else {
                        band.height()
                    };
                    let y0 = band.center().y - h / 2.0;
                    Some(Rect::new(band.x0, y0, band.x0 + w, y0 + h))
                }
            }
            Part::Title(_)
            | Part::Leading(_)
            | Part::Action(..)
            | Part::More(_)
            | Part::StatusAction => None,
        };
        if let (Some(slot), Some(rect)) = (placed.get_mut(index), rect) {
            *slot = Some(rect);
        }
    }
    for column in Column::ALL {
        place_header(inputs, &g, column, ctx, &mut placed)?;
    }
    place_status_action(inputs, &g, ctx, &mut placed)?;
    for (index, rect) in placed.into_iter().enumerate() {
        let rect = rect.unwrap_or(Rect::ZERO);
        let rect = if rect.width() < 0.0 || rect.height() < 0.0 {
            Rect::ZERO
        } else {
            rect
        };
        ctx.place(index, rect)?;
    }
    Ok(size)
}

/// A bar control's rect inside the slot the bar gives it: its own drawn size, centred there.
fn bar_control(
    ctx: &mut ManualContext<'_>,
    index: usize,
    slot: Rect,
) -> Result<Rect, WidgetLayoutError> {
    if slot.width() <= 0.0 || slot.height() <= 0.0 {
        return Ok(Rect::ZERO);
    }
    let (w, h) = measure(ctx, index, Some(slot.width()))?;
    let w = if w > 0.0 {
        w.min(slot.width())
    } else {
        slot.width()
    };
    let h = if h > 0.0 {
        h.min(slot.height())
    } else {
        slot.height()
    };
    let centre = slot.center();
    Ok(Rect::new(
        centre.x - w / 2.0,
        centre.y - h / 2.0,
        centre.x + w / 2.0,
        centre.y + h / 2.0,
    ))
}

/// A part's natural size, within `width` when given.
pub(super) fn measure(
    ctx: &mut ManualContext<'_>,
    index: usize,
    width: Option<f64>,
) -> Result<(f64, f64), WidgetLayoutError> {
    let natural = ManualContext::measure(
        ctx,
        index,
        Size {
            width: MeasureConstraint::Intrinsic,
            height: MeasureConstraint::Intrinsic,
        },
    )?
    .size;
    let natural = (f64::from(natural.width), f64::from(natural.height));
    let Some(bound) = width.map(|w| w.max(0.0)) else {
        return Ok(natural);
    };
    if natural.0 <= bound {
        return Ok(natural);
    }
    let proposal = Size {
        width: MeasureConstraint::AtMost(f32_of_f64(bound)),
        height: MeasureConstraint::Intrinsic,
    };
    let measured = ManualContext::measure(ctx, index, proposal)?.size;
    Ok((f64::from(measured.width), f64::from(measured.height)))
}

/// What a column's header row settled on, published for the shell to name for an audit, or
/// cleared where the window folds the row away.
fn publish(inputs: &Inputs, column: Column, row: Option<super::HeaderRowFacts>) {
    let mut fits = inputs.fit.borrow_mut();
    at_mut(&mut fits, column).header = row;
}

/// Lay out one header row: the title at its measured width after the
/// leading buttons, the actions trailing (labelled buttons collapsing to
/// their icons, then the rest moving into the More menu when they do not
/// fit), and the leading fill between them.
#[allow(
    clippy::too_many_lines,
    reason = "one row's layout is one ordered decision: title, actions, overflow, leading"
)]
fn place_header(
    inputs: &Inputs,
    g: &NavGeometry,
    column: Column,
    ctx: &mut ManualContext<'_>,
    placed: &mut [Option<Rect>],
) -> Result<(), WidgetLayoutError> {
    let header = g.header(column);
    let ci = column.index();
    let index_of = |part: Part| inputs.parts.iter().position(|p| *p == part);
    publish(inputs, column, None);
    if header == Rect::ZERO || header.width() <= 0.0 {
        return Ok(());
    }
    let m = &inputs.header_metrics(f64::from(ctx.available().width));
    // A row whose view switch stands on the line under it is twice the row's height: the title
    // and the actions stand in the first line, the switch in the second.
    let line = header.height().min(m.header);
    let two_lines = header.height() > line + 0.5;
    let row = Rect::new(header.x0, header.y0, header.x1, header.y0 + line);
    let cy = row.center().y;
    let lead = g.lead_end(column, m);
    let trail = g.trail_start(column, m).max(lead);
    let avail = trail - lead;
    let centred = |x0: f64, w: f64, h: f64| -> Rect {
        let h = h.min(row.height()).max(0.0);
        Rect::new(x0, cy - h / 2.0, x0 + w.max(0.0), cy + h / 2.0)
    };

    // What the title says, measured once here (which also finds the least width its words read
    // in), since whether the row gives it room decides which of its actions stand beside it.
    let count = inputs.actions.get(ci).copied().unwrap_or(0);
    let status_row = column == g.status_column() && inputs.status_action;
    let mut alternatives = (0.0, 0.0);
    let mut least_title = None;
    let measured_title = match index_of(Part::Title(column)) {
        Some(index) => {
            let (mut tw, th) = measure(ctx, index, None)?;
            if let Some(title) = ctx
                .widget(index)
                .and_then(|widget| widget.as_any())
                .and_then(|any| any.downcast_ref::<super::header_parts::HeaderTitle>())
            {
                alternatives = (title.name_width(), title.short_width());
                least_title = Some(title.least_width);
                // Reserve the words before fitting the actions. The title
                // receives the spare width below and paints its count there
                // when it fits. A changing count must never move a command.
                if count > 0 && !inputs.actions_listed && !status_row {
                    tw = tw.min(title.name_width().ceil());
                }
            }
            Some((index, tw, th))
        }
        None => None,
    };
    let title_whole = measured_title.map_or(0.0, |(_, tw, _)| tw);

    let mut items: Vec<(usize, f64, f64)> = Vec::with_capacity(count);
    let mut strips: Vec<bool> = Vec::with_capacity(count);
    let mut unread: Vec<bool> = Vec::with_capacity(count);
    for i in 0..count {
        if let Some(index) = index_of(Part::Action(column, i)) {
            let widget = ctx.widget(index);
            let strip = widget.and_then(super::hosted_toolbar).is_some();
            let activity = widget.is_some_and(super::change_mark);
            let control = widget.is_some_and(|action| {
                (super::button_of(action).is_none() || activity) && !super::link_action(action)
            });
            let (w, h) = measure(ctx, index, Some(avail))?;
            // A change can quote a whole message. Match the web catch-up
            // control and preserve its full label in the tooltip and review.
            let w = if activity { w.min(216.0) } else { w };
            // A row weighs an action it has no face for by nothing: one measured before its
            // label's metrics arrive answers nothing, and folding it on that width is a press
            // no person can make and no reader can name. Such an action stands as the row's
            // own square until its face comes, rather than waiting in the menu.
            unread.push(w <= 0.0);
            // A strip the app hosts folds its own commands into its own menu: the row weighs it by
            // the least it stands in, its most important command beside its menu's chip, with what
            // a wrapper around it (its padding) takes, so the row's own buttons (a File menu) keep
            // their place beside a strip longer than the row, and the strip takes the room they
            // leave it below. A strip with no command to fold weighs what it measures.
            let least = ctx
                .widget(index)
                .and_then(super::hosted_toolbar)
                .and_then(|toolbar| Some((toolbar.least_length()?, toolbar.length())));
            let w = match least {
                Some((least, inner)) if w > 0.0 => {
                    let (whole, _) = measure(ctx, index, None)?;
                    w.min(least + (whole - inner).max(0.0))
                }
                _ => w,
            };
            // A control the row cannot fold (a File menu) stands at least the row's own square: a
            // bound narrower than its button would cut the button the row stands, and a press
            // would land on the column behind it.
            let w = if control { w.max(m.chip) } else { w };
            // An action the row stands never takes less than the row's own square, whichever form
            // it is measured in: one measured before its face is known (a font not read yet, a
            // theme not arrived) answers nothing, and a control standing at nothing is one no
            // person presses and no reader names. What the row cannot hold folds into its
            // overflow, as every action it cannot stand does; it is never dropped.
            let w = w.max(m.chip);
            let h = h.max(m.chip);
            items.push((index, w, h));
            strips.push(strip);
        }
    }
    // The strip of the window's views, when it stands in this row.
    let tabs: Option<usize> = (0..items.len()).find(|i| {
        items
            .get(*i)
            .is_some_and(|(part, _, _)| ctx.widget(*part).is_some_and(super::view_tabs))
    });
    let fit_cell = Rc::clone(&inputs.fit);
    let mut fits = fit_cell.borrow_mut();
    let fit = at_mut(&mut fits, column);
    fit.tabs = tabs;
    if fit.capable.len() != items.len() {
        fit.capable.resize(items.len(), false);
        fit.full.resize(items.len(), None);
    }
    let mut full = Vec::with_capacity(items.len());
    let mut compact = Vec::with_capacity(items.len());
    for (i, (index, w, _)) in items.iter().enumerate() {
        let capable = fit.capable.get(i).copied().unwrap_or(false);
        // Whether the button stands folded now, as it is, not as an earlier layout left it: the
        // host may have rebuilt the view's action since.
        let now = ctx
            .widget(*index)
            .and_then(super::button_of)
            .is_some_and(|button| button.is_shown_compact());
        // A path or document toolbar gets the space the activity sentence
        // would occupy. Reserve the face even on the first layout and when
        // switching from a header that cached the full sentence.
        if capable && inputs.leading[ci] && ctx.widget(*index).is_some_and(super::change_mark) {
            full.push(m.chip);
            compact.push(m.chip);
        } else if capable && now {
            full.push(fit.full.get(i).copied().flatten().unwrap_or(*w));
            compact.push(*w);
        } else {
            if let Some(slot) = fit.full.get_mut(i) {
                *slot = Some(*w);
            }
            full.push(*w);
            // A control that folds takes its folded width in a chip's room, not the chip's:
            // a picker carries its words and its chevron, and a row that gave it a chip's
            // few points would show a press too small to take.
            let narrow = if capable {
                measure(ctx, *index, Some(m.chip))?.0.max(m.chip)
            } else {
                *w
            };
            compact.push(narrow);
        }
    }
    let more = index_of(Part::More(column));
    let more_control = more.filter(|_| !inputs.actions_listed);
    // The row's menu is one of the header's chips, as wide as the controls beside it: a wider
    // button would take room the row's actions read in.
    let more_w = match more_control {
        Some(index) => measure(ctx, index, None)?.0.min(m.chip),
        None => 0.0,
    };
    // What gives way where the row cannot hold everything it has, first to last: the app's
    // primary action takes the line under the row; then the view switch takes that line at the
    // whole width of its choices, or, where the line cannot hold them beside the primary, waits
    // in the row's menu with every choice named there; then the row's other buttons fold into
    // its menu; and only a title the row cannot hold whole even alone goes away. A wider row
    // never shows less than a narrower one, and nothing stands cut to a stub.
    let worded = fit.words;
    // Only the action the app marks primary moves to the line: a row with none folds its buttons.
    let main_action = worded;
    // The primary's words, measured now: the width read while the action stood compact is its
    // icon's, and the row must hold the face it says.
    let primary_words =
        match main_action.and_then(|main| items.get(main).map(|item| (main, item.0))) {
            Some((main, part)) => {
                let stored = full.get(main).copied().unwrap_or(0.0);
                let fresh = measure(ctx, part, Some(avail)).map_or(stored, |(width, _)| width);
                stored.max(fresh)
            }
            None => 0.0,
        };
    // The switch's whole choices, never the picker it folds to in less room: a switch that fits
    // only by hiding its choices has given way already. Measuring it first fills a segment
    // strip's own widths; the strip then says the width its choices take side by side, and a
    // switch that does not know is weighed at the width it measures.
    // A line of its own needs only the least width the switch shows every choice in.
    let (switch_whole, switch_least) = match tabs
        .and_then(|index| items.get(index))
        .map(|(part, _, _)| *part)
    {
        Some(part) => {
            let measured = measure(ctx, part, None)?.0;
            let strip = ctx.widget(part).and_then(super::view_switch);
            let whole = strip
                .and_then(tilo_ui::widget::ToggleGroup::whole_width)
                .unwrap_or(measured);
            let least = strip
                .and_then(tilo_ui::widget::ToggleGroup::least_whole_width)
                .map_or(whole, |least| least.min(whole));
            (whole, least)
        }
        None => (0.0, 0.0),
    };
    // The actions from the first the app keeps in the menu on never stand in the row.
    let menu_from = fit
        .menu_from
        .map_or(items.len(), |from| from.min(items.len()));
    // The row's menu stands whatever the row holds where the app has rows of its own or actions
    // it keeps there; else only for what folds, which nothing does where everything fits.
    let menu_kept = more_control.is_some() && (inputs.app_menu || menu_from < items.len());
    let others: Vec<f64> = (0..menu_from)
        .filter(|index| Some(*index) != main_action && Some(*index) != tabs)
        .map(|index| compact.get(index).copied().unwrap_or(0.0))
        .collect();
    // A sidebar dragged a few pixels narrower can still hold the same
    // controls. Spend up to half the spacing before folding an icon into
    // an equally wide More button. Leave the hit targets and gutter intact.
    let mut gap = m.gap;
    if column == Column::Sidebar && title_whole > 0.0 && !inputs.actions_listed {
        let mut room = avail - title_whole;
        for (i, width) in compact.iter().take(menu_from).enumerate() {
            room -= width;
            let overflow = menu_kept || i + 1 < menu_from;
            let spare = room - if overflow { more_w } else { 0.0 };
            let slots = i + 1 + usize::from(overflow);
            let fitting = (spare / f64_of_usize(slots)).floor();
            if fitting < m.gap * 0.5 {
                break;
            }
            gap = m.gap.min(fitting);
        }
    }
    // Back, sidebar and window controls occupy the first row only. Give
    // the view switch the same leading edge as the content below it.
    let line_lead = (g.column(column).x0 + m.row.gutter).min(lead);
    let line_avail = (g.line_trail(column, m) - line_lead).max(0.0);
    // A leading toolbar can fold every command, but its overflow button must
    // still have a full hit target beside Back and the primary action.
    let strip = index_of(Part::Leading(column))
        .and_then(|part| ctx.widget(part))
        .and_then(super::hosted_toolbar);
    let toolbar = strip.is_some();
    let reserved = if toolbar { m.chip + gap } else { 0.0 };
    let widths = RowWidths {
        title: title_whole,
        primary: primary_words,
        icon: main_action
            .filter(|&i| fit.capable.get(i).copied().unwrap_or(false))
            .and_then(|i| compact.get(i).copied()),
        switch: switch_whole,
        switch_least,
        others: &others,
        menu: if menu_kept { more_w } else { 0.0 },
        gap,
    };
    let mut given = give_way(&widths, (avail - reserved).max(0.0), line_avail);
    // On a phone, try the same title forms as the narrow bar below
    // before spending a whole second row on a single icon. Only trailing
    // commands can move to More, and hosted controls need their own room.
    if given.primary_line
        && inputs.window_controls.is_some()
        && !toolbar
        && tabs.is_none()
        && main_action == Some(0)
        && fit.controls.is_empty()
        && !others.is_empty()
        && more_w > 0.0
    {
        let icon = widths.icon.unwrap_or(primary_words);
        let room = avail - icon - more_w - 2.0 * gap;
        let forms = if avail < NARROW_BAR {
            alternatives
        } else {
            (0.0, 0.0)
        };
        if icon > 0.0
            && (widths.icon.is_some() || icon <= m.chip)
            && [title_whole, forms.0, forms.1]
                .into_iter()
                .any(|width| width > 0.5 && width <= room)
        {
            given.primary_line = false;
            given.primary_icon = widths.icon.is_some();
        }
    }
    // Trade the primary label for a second priority group if it fits.
    // At smaller widths keep the first group by the same rule.
    if let Some(strip) = strip
        && !given.primary_line
        && !given.primary_icon
        && widths.icon.is_some()
        && tabs.is_none()
    {
        let (one, two) = strip.command_lengths().unwrap_or_else(|| {
            let full = strip.length();
            (full, full)
        });
        given.primary_icon = [two, one].into_iter().any(|tools| {
            tools > m.chip
                && give_way(&widths, (avail - tools - gap).max(0.0), line_avail).primary_icon
        });
    }
    let fold_for_toolbar = toolbar
        && given.primary_line
        && main_action.is_some_and(|i| {
            fit.capable.get(i).copied().unwrap_or(false)
                && compact.get(i).copied().unwrap_or(primary_words)
                    + reserved
                    + if menu_kept { more_w + gap } else { 0.0 }
                    <= avail
        });
    let primary_line =
        !inputs.actions_listed && main_action.is_some() && given.primary_line && !fold_for_toolbar;
    let primary_icon = !inputs.actions_listed && (given.primary_icon || fold_for_toolbar);
    // A primary at its icon stands in the row at the width its icon takes.
    if primary_icon && let Some(main) = main_action {
        let icon = compact.get(main).copied().unwrap_or(0.0);
        if let Some(slot) = full.get_mut(main) {
            *slot = icon;
        }
    }
    let switch_place = tabs
        .filter(|_| !inputs.actions_listed)
        .map(|_| given.switch);
    let tabs_line = matches!(switch_place, Some(SwitchPlace::Line | SwitchPlace::Menu));
    let switch_in_menu = switch_place == Some(SwitchPlace::Menu);
    fit.primary_line = primary_line;
    fit.switch_on_line = switch_place == Some(SwitchPlace::Line);
    fit.switch_in_menu = switch_in_menu;
    // A switch that stands in the row stands at its choices' whole width, never folded.
    if switch_place == Some(SwitchPlace::Row)
        && switch_whole > 0.0
        && let Some(tabs) = tabs
    {
        for widths in [&mut full, &mut compact] {
            if let Some(slot) = widths.get_mut(tabs) {
                *slot = switch_whole;
            }
        }
    }
    // The row's menu and the switch's overflow are one control wherever both would show: the
    // menu names the views the switch could not hold whole at its top. A row with no menu of
    // its own leaves the switch its overflow, and a switch that holds every view shows none.
    fit.tabs_merged = false;
    // The view switch and the primary stand in the row while they fit there; either takes no
    // room of the row's once it stands on the line under it.
    let in_row = |index: usize| {
        (Some(index) != tabs || !tabs_line) && (Some(index) != main_action || !primary_line)
    };
    // A run of `widths` as the row stands it: the view switch's line is not in it.
    let run = |widths: &[f64], shown: usize| -> f64 {
        (0..shown.min(items.len()))
            .filter(|index| in_row(*index))
            .enumerate()
            .map(|(kept, index)| {
                let width = widths.get(index).copied().unwrap_or(0.0);
                if kept == 0 { width } else { gap + width }
            })
            .sum()
    };
    let trailing = |widths: &[f64], shown: usize| -> f64 {
        let mut width = run(widths, shown);
        let rest = (0..items.len()).any(|index| in_row(index) && index >= shown);
        // The row's menu stands for what waits in it: the row's own actions, the app's own rows,
        // and the view switch's choices where the switch has no line to stand in.
        if more_control.is_some() && (rest || inputs.app_menu || switch_in_menu) {
            width += if width > 0.0 { gap + more_w } else { more_w };
        }
        width
    };
    // The actions the row never gives up: those, every control it hosts, and those before them.
    // The view switch is one whatever line it stands on, so the row's menu never names it. An
    // action the row measured at nothing is one it never gives up either: with no face to weigh
    // there is no width that could say it does not fit, so it stands as the row's own square
    // until its label's metrics arrive.
    let mut controls: Vec<usize> = fit.controls.clone();
    for (index, unread) in unread.iter().enumerate() {
        if *unread && !controls.contains(&index) {
            controls.push(index);
        }
    }
    controls.sort_unstable();
    // The buttons before the app's primary action stand, since a row stands its controls from
    // the start, and the primary itself never leaves the row.
    let primary_keep = if inputs.actions_listed {
        0
    } else {
        fit.primary.map_or(0, |primary| primary + 1)
    };
    // The actions the row never gives up: those, every control it hosts, and those before them.
    // A view switch on the line under the row, or in its menu, holds no place in it.
    let never = if inputs.actions_listed {
        0
    } else {
        let control = controls
            .iter()
            .rfind(|control| in_row(**control))
            .map_or(0, |control| control + 1);
        primary_keep.max(control).min(items.len())
    };
    // A column too narrow to hold even those keeps none of them in its row: what it cannot stand
    // waits in the row's menu, rather than spilling past the column's own edge. A row whose title
    // stands whole leaves its buttons only what the title does not take: the ones that do not fit
    // there wait in the row's menu, so a narrow window still says what it shows.
    let title_room = if title_whole > 0.0 {
        title_whole + gap
    } else {
        0.0
    };
    let must = if trailing(&compact, never) + title_room <= avail {
        never
    } else {
        0
    };
    // A column too narrow for the row its buttons make stands what a menu could not carry: the
    // app's primary action, narrowed to its icon before it ever leaves the row, and each control
    // that cannot fold what it holds (a window's mark, a view switch). A control that folds its
    // own commands — a strip the app hosts, a toolbar — gives way and folds them, rather than
    // pushing the primary or the mark out of the row. What is left of the row's buttons waits in
    // the menu, which runs them.
    let mut forced: Vec<(usize, f64)> = Vec::new();
    if must == 0 && !inputs.actions_listed {
        // The primary keeps its words even here: it is never the action that folds to its icon.
        // A row with a whole title keeps it: the controls stand only in what the title leaves,
        // and a control that does not fit there waits in the row's menu instead of taking the
        // title's room. The primary stands on the line under, so it is no control of this row.
        // Words the row would say give way to a title it keeps whole at the window's own bar:
        // the menu runs them. Elsewhere the primary keeps its words.
        let primary = if primary_line || (title_whole > 0.0 && inputs.window_controls.is_some()) {
            None
        } else {
            fit.words.and_then(|worded| {
                let width = full.get(worded).copied().unwrap_or(0.0);
                (width > 0.0).then_some((worded, width))
            })
        };
        let row_avail = if title_whole > 0.0 {
            (avail - title_whole - gap).max(0.0)
        } else {
            avail
        };
        let mut row_controls: Vec<(usize, f64, bool)> = Vec::with_capacity(controls.len());
        for control in &controls {
            if Some(*control) == tabs && tabs_line {
                continue;
            }
            let Some((part, natural, _)) = items.get(*control) else {
                continue;
            };
            let hosted = ctx.widget(*part).and_then(super::hosted_toolbar).is_some();
            let narrow = ctx
                .widget(*part)
                .and_then(|widget| {
                    tilo_ui_base::widget::capability::capability::<
                        dyn tilo_ui_base::widget::capability::Narrows,
                    >(widget)
                })
                .and_then(|narrows| narrows.narrow_width());
            // The view switch stands at its choices' whole width or not in the row at all.
            let width = if Some(*control) == tabs && switch_whole > 0.0 {
                switch_whole
            } else {
                narrow.unwrap_or(*natural)
            };
            row_controls.push((*control, width, hosted));
        }
        forced = short_row_keeps(primary, &row_controls, row_avail, more_w, gap);
        for (index, width) in &forced {
            if let Some(slot) = full.get_mut(*index) {
                *slot = *width;
            }
            if let Some(slot) = compact.get_mut(*index) {
                *slot = *width;
            }
        }
    }
    let forced = (!forced.is_empty()).then_some(forced);
    let kept = if inputs.actions_listed {
        0
    } else {
        fit.menu_from
            .map_or(items.len(), |from| from.min(items.len()))
    };
    // What the row gives its title up against is the actions it never gives up, menu apart.
    let kept = kept.max(must);

    // The title: what it says, and what its actions must leave it. A title the row can give
    // only an ellipsis is given no width at all rather than a name that reads as nothing: the
    // column goes unnamed there, as it does where the page shows its own title.
    let mut start = lead;
    let mut title: Option<(usize, f64, f64, f64)> = None;
    if let Some((index, tw, th)) = measured_title {
        let floor = if let Some(forced) = &forced {
            if title_whole > 0.0 {
                // A title the row keeps whole leaves the controls only the row's menu beside it:
                // what the menu does not need is the title's, and the primary's words count only
                // where it still stands in the row.
                let primary_room = if primary_line {
                    0.0
                } else {
                    main_action.map_or(0.0, |main| full.get(main).copied().unwrap_or(0.0) + gap)
                };
                primary_room
                    + if more_control.is_some() || inputs.app_menu {
                        gap + more_w
                    } else {
                        0.0
                    }
            } else {
                let mut floor = forced_row_floor(forced, primary_keep, &strips, gap, more_w);
                // The primary stands on the line under the row: it takes none of the room the
                // title reads in, and the title holds its row whole while the controls fit beside
                // it.
                if primary_line && let Some(main) = main_action {
                    let main_w = full.get(main).copied().unwrap_or(0.0);
                    floor = (floor - main_w - gap).max(0.0);
                }
                floor
            }
        } else {
            // The primary's words are room the title must leave, though no decision above counted
            // them: a row that sized the title against the icon the primary could show lays the
            // title over the words the row stands. One that stands under the row leaves the title
            // the row's room.
            // The row's menu stands in the row, and the title leaves it its room once, whether or
            // not the actions above were counted with it.
            let kept_run = run(&compact, must);
            let floor = kept_run
                + match (more_control.is_some(), kept_run > 0.0) {
                    (true, true) => gap + more_w,
                    (true, false) => more_w,
                    (false, _) => 0.0,
                };
            if primary_line {
                floor
            } else {
                floor
                    + worded.map_or(0.0, |worded| {
                        (full.get(worded).copied().unwrap_or(0.0)
                            - compact.get(worded).copied().unwrap_or(0.0))
                        .max(0.0)
                    })
            }
        };
        let spare = if floor > 0.0 {
            (avail - floor - gap).max(0.0)
        } else {
            avail
        };
        // A title says its whole words or goes away: a word cut to a letter and an ellipsis
        // carries less than the window's name in the window's menu.
        let width = if spare + 0.5 >= tw {
            tw.min(spare).clamp(0.0, avail)
        } else {
            0.0
        };
        title = Some((index, width, tw, th));
        if let Some(slot) = placed.get_mut(index) {
            *slot = Some(centred(lead, width, th));
        }
        if width > 0.0 {
            start = lead + width + gap;
        }
    }
    // The window's own bar keeps its title and its primary together where it can, in this
    // order: the title's words with the primary as its icon, the title's short form with it,
    // the words without it, the short form without it. The row stands the first that fits; a
    // phone's bar keeps New event a press away wherever the words can give it room.
    let mut title_whole = title_whole;
    let mut primary_keep = primary_keep;
    let mut short_stands = false;
    // Only a window's bar too narrow for its title's words takes the plan: a wide bar keeps the
    // title and its buttons as it always has.
    if inputs.window_controls.is_some() && title_whole > 0.0 && avail < NARROW_BAR {
        let long_words = title_whole;
        // What the row's buttons take at their narrowest: the primary, the controls and the
        // menu. The title gets what the bar leaves them.
        let floor = trailing(&compact, never);
        let room = (avail - floor - gap).max(0.0);
        let primary_w = fit
            .primary
            .map(|main| compact.get(main).copied().unwrap_or(0.0) + gap)
            .unwrap_or(0.0);
        let with_primary = |need: f64| need > 0.5 && need <= room + 0.5;
        let without_primary = |need: f64| need > 0.5 && need <= room + primary_w + 0.5;
        let (name, short) = alternatives;
        let forms = [long_words, name, short];
        let (need, keep_primary) = forms
            .into_iter()
            .find(|width| with_primary(*width))
            .map_or_else(
                || {
                    (
                        forms
                            .into_iter()
                            .find(|width| without_primary(*width))
                            .unwrap_or(long_words),
                        false,
                    )
                },
                |width| (width, true),
            );
        title_whole = need;
        if !keep_primary {
            primary_keep = 0;
        }
        if need > 0.5 && need + 0.5 < long_words {
            short_stands = true;
            if let Some((index, _, _, th)) = title {
                if let Some(slot) = placed.get_mut(index) {
                    *slot = Some(centred(lead, need, th));
                }
                start = lead + need + gap;
                title = Some((index, need, need, th));
            }
        }
    }
    let band = (trail - start).max(0.0);

    // The title is cut short only once every action has given what it can: where the row leaves it
    // nothing at all, its buttons show their icons rather than their words.
    let title_starved = title.is_some_and(|(_, width, words, _)| words > 0.5 && width <= 0.5);
    // A title the row keeps whole is what it shows, and what the actions give way to: an action
    // that would crowd it waits in the row's menu, the app's primary included, where a narrow
    // window still says the place one is in.
    let title_kept = title.is_some_and(|(_, width, words, _)| words > 0.5 && width + 0.5 >= words);
    // The form the row stands in: every action's words where they fit, else the secondary ones as
    // icons with the primary saying its words, else the primary alone, else all as icons.
    // A primary on the line under the row says its words there: the row weighs no words of it.
    let words = fit
        .words
        .filter(|words| *words < kept && !primary_line && !primary_icon);
    let menu_stands = menu_kept || (more_control.is_some() && switch_in_menu);
    let row_widths: Vec<(usize, f64)> = (0..menu_from)
        .filter(|index| in_row(*index))
        .map(|index| (index, compact.get(index).copied().unwrap_or(0.0)))
        .collect();
    let (mut use_compact, words_labelled, shown) = if forced.is_some() {
        // The primary and the controls stand, the primary at its icon: every other button waits
        // in the menu. The window's own bar gives its whole title the place the buttons before
        // the primary would take: the menu runs those, and the window still says what it shows.
        (true, false, primary_keep)
    } else if (!title_starved || tabs_line) && trailing(&full, kept) <= band {
        (false, false, kept)
    } else if (!title_starved || tabs_line)
        && let Some(words) = words
        && trailing(&compact, kept) + full[words] - compact[words] <= band
    {
        (true, true, kept)
    } else if (!title_starved || tabs_line)
        && let Some(words) = words
        && trailing(&full, (words + 1).max(must)) <= band
    {
        (false, true, words + 1)
    } else if trailing(&compact, kept) <= band {
        (true, false, kept)
    } else {
        // The toolkit's one overflow rule: how many of the row's controls fit beside the API's own
        // button. What does not fit is named in the menu, never dropped from the row.
        let fits = shown_in_row(
            &row_widths,
            items.len(),
            band,
            gap,
            gap + more_w,
            menu_stands,
        );
        (true, false, fits.min(kept).max(must).max(primary_keep))
    };
    // What the row never gives up stands, whatever form it settled on: the primary and the
    // control it hosts keep their place in the row.
    let mut shown = shown.max(must);
    // A title the row first gave no width at all is never left unnamed for actions that could
    // wait in the row's menu: those that do not fit beside its whole words fold there, so a
    // narrow window still says what it shows — the day, the document, the page — and its
    // actions wait a press away in the row's menu. A title the row cannot hold even then goes,
    // as it did.
    if title_starved && title_whole > 0.5 && !tabs_line {
        let room = (band - title_whole - gap).max(0.0);
        let beside = shown_in_row(
            &row_widths,
            items.len(),
            room,
            gap,
            gap + more_w,
            menu_stands,
        );
        shown = shown.min(beside).max(must);
    }
    use_compact |= primary_icon;
    // What each action takes: the row's narrower width, but for the primary where it says its words.
    let mut widths: Vec<f64> = (0..items.len())
        .map(|i| {
            if Some(i) == worded && !primary_icon {
                // The words the primary says, measured now: the width read while the action stood
                // compact is its icon's, and a face clamped to that cuts the words it says.
                let fresh = items.get(i).map_or(full[i], |(part, _, _)| {
                    measure(ctx, *part, Some(avail))
                        .map(|(width, _)| width)
                        .unwrap_or(full[i])
                });
                full[i].max(fresh)
            } else if use_compact && !(words_labelled && Some(i) == words) {
                compact[i]
            } else {
                full[i]
            }
        })
        .collect();
    fit.compact = use_compact;
    fit.words_labelled = worded.is_some() && !primary_icon;
    fit.shown = Some(shown);
    fit.control_only = None;
    let primary = fit.primary;
    let mut standing: Vec<usize> = (0..shown).collect();
    if let Some(forced) = &forced {
        for (index, _) in forced {
            if !standing.contains(index) {
                standing.push(*index);
            }
        }
    }
    // A control the row hosts always keeps its place: the menu could run none.
    for control in &controls {
        if Some(*control) == tabs && tabs_line {
            continue;
        }
        if !standing.contains(control) {
            standing.push(*control);
        }
    }
    // A strip the app hosts in the row (a toolbar) stands wherever the row keeps its buttons: the
    // strip folds its own commands by priority into its own menu, and the row's buttons give way
    // around it, since a menu row could never run a strip.
    for index in 0..items.len() {
        if strips.get(index).copied().unwrap_or(false) && !standing.contains(&index) {
            standing.push(index);
        }
    }
    standing.retain(|index| in_row(*index));
    standing.sort_unstable();
    let overflow = (0..items.len()).any(|index| in_row(index) && !standing.contains(&index));
    // The app's own rows keep the More standing even where every action fits: one More per
    // window, the app's rows behind it.
    let more_size = match (overflow || inputs.app_menu || switch_in_menu, more_control) {
        (true, Some(index)) => Some((index, measure(ctx, index, None)?)),
        _ => None,
    };
    // One overflow wherever both would show: a row that shows its menu and a switch that cannot
    // hold every view name the rest in that menu, at any line the two stand on.
    fit.tabs_merged = more_size.is_some() && tabs.is_some();
    let mut total: f64 = standing
        .iter()
        .map(|index| widths.get(*index).copied().unwrap_or(0.0))
        .sum::<f64>()
        + gap * f64_of_usize(standing.len().saturating_sub(1));
    if let Some((_, (mw, _))) = more_size {
        total += if standing.is_empty() { mw } else { gap + mw };
    }
    // The strip folds its own commands: it takes the room the row's buttons leave it, rather than
    // the narrow width its fold measured while the row asked what it could use. A strip with no
    // room left keeps that width, and its commands wait in its own menu.
    let hosted: Vec<usize> = standing
        .iter()
        .copied()
        .filter(|index| strips.get(*index).copied().unwrap_or(false))
        .collect();
    if !hosted.is_empty() {
        let measured: f64 = hosted
            .iter()
            .map(|index| widths.get(*index).copied().unwrap_or(0.0))
            .sum();
        let rest = total - measured;
        let room = (band - rest).max(0.0);
        let each = room / f64_of_usize(hosted.len().max(1));
        // The strip is measured at the width it stands at, so the size it lays itself out to and
        // the place the row gives it agree: a strip measured at one width and placed at another
        // asks for a pass at every frame and a window never settles.
        let mut placed_total = rest;
        for &index in &hosted {
            let part = items.get(index).map_or(0, |(part, _, _)| *part);
            let (w, _) = measure(ctx, part, Some(each))?;
            let w = if w > 0.0 { w.min(each) } else { each };
            if let Some(slot) = widths.get_mut(index) {
                *slot = w;
            }
            placed_total += w;
        }
        total = placed_total;
    }
    // An action the row cannot hold waits in its menu, which names it and runs it, rather than
    // standing past the column's trailing edge where no press reaches it. The row gives up its
    // last buttons first, and never what it stands whatever the room: the primary, a control it
    // hosts (a File menu, a view switch), a strip that folds its own commands, or one the row
    // kept because nothing else could stand.
    let room = (trail - start).max(0.0);
    if wider_than_room(total, room) {
        let mut foldable: Vec<usize> = standing
            .iter()
            .copied()
            .filter(|index| {
                *index >= must
                    && Some(*index) != words
                    && (Some(*index) != primary || (title_kept && inputs.window_controls.is_some()))
                    && !controls.contains(index)
                    && !strips.get(*index).copied().unwrap_or(false)
                    && forced
                        .as_ref()
                        .is_none_or(|forced| !forced.iter().any(|(held, _)| held == index))
            })
            .collect();
        let mut more = more_size;
        while wider_than_room(total, room) {
            let Some(index) = foldable.pop() else { break };
            standing.retain(|held| *held != index);
            // The menu runs from where the row stops showing: the first action it holds and those
            // after it wait there.
            if let Some(shown) = fit.shown.as_mut() {
                *shown = (*shown).min(index);
            }
            if more.is_none()
                && let Some(part) = more_control
            {
                more = Some((part, measure(ctx, part, None)?));
            }
            total = standing
                .iter()
                .map(|index| widths.get(*index).copied().unwrap_or(0.0))
                .sum::<f64>()
                + gap * f64_of_usize(standing.len().saturating_sub(1));
            if let Some((_, (mw, _))) = more {
                total += if standing.is_empty() { mw } else { gap + mw };
            }
        }
    }
    // A hosted control can be wider than its compact estimate. Once the
    // last foldable action has moved into More, reclaim the title before
    // letting a view switch or another irreplaceable command run offscreen.
    if wider_than_room(total, room)
        && let Some((index, width, words, height)) = title
        && width > 0.0
    {
        if let Some(slot) = placed.get_mut(index) {
            *slot = Some(Rect::ZERO);
        }
        title = Some((index, 0.0, words, height));
        start = lead;
    }
    let mut x = (trail - total).max(start.min(trail));
    let actions_x0 = if total > 0.0 { x } else { trail };
    // The title was given what the actions must leave it, and the row often keeps fewer of them
    // than that: the gap between the title and the first control is the title's where no
    // leading fill stands there to take it. It takes all of that gap, not just the width its
    // words measure: a box sized to the measure itself cuts the last glyph as soon as the
    // renderer that paints the words shapes them a hair wider than the measure that sized the
    // box.
    // A title the row first gave no width at all — its actions asked for words the row could not
    // hold — takes that room back once the actions stand as icons: the words beside them read
    // again, rather than the column going unnamed with room left empty in its row. A leading
    // control does not stand in its way: the title starts after it, so the room it takes is its
    // own.
    // A column whose row holds a line of status keeps to what it says, and leaves the rest of
    // the row to the message: its title takes its words, never the message's room.
    if let Some((index, width, tw, th)) = title {
        let end = if total > 0.0 { actions_x0 - gap } else { trail };
        let spare = (end - lead).clamp(0.0, avail);
        // A title that says nothing — the page shows its own heading, or edits it in a field —
        // takes no room at all: the row keeps none of it, and the page names itself.
        // Once actions collapse, a long title can fit in its elided form even if
        // the first pass had to drop it entirely. Use the measured glyphs here
        // too so we never restore just an ellipsis.
        let opens = tw > 0.5 && (width > 0.0 || spare + 0.5 >= least_title.unwrap_or(tw).min(tw));
        if opens && spare > width + 0.5 {
            // A short form that stands keeps the band its words take and the one gap the row
            // keeps after a title: extending it would paint the words it stood for instead.
            let takes = if status_row {
                tw.min(spare)
            } else if short_stands {
                (tw + gap).min(spare)
            } else {
                spare
            };
            if let Some(slot) = placed.get_mut(index) {
                *slot = Some(centred(lead, takes, th));
            }
            if !status_row {
                start = lead + takes + gap;
            }
            title = Some((index, takes, tw, th));
        }
    }
    for (k, (index, _, h)) in items.iter().enumerate() {
        if (Some(k) == tabs && tabs_line) || (Some(k) == main_action && primary_line) {
            continue;
        }
        let rect = if standing.contains(&k) {
            let w = widths.get(k).copied().unwrap_or(0.0);
            let rect = centred(x, w, *h);
            x += w + gap;
            rect
        } else {
            Rect::ZERO
        };
        if let Some(slot) = placed.get_mut(*index) {
            *slot = Some(rect);
        }
    }
    // The line under the row holds the primary action's words and the view switch's whole
    // choices where the row could not: the switch from the line's leading end, the primary at its
    // trailing end, and the row's menu in the row above. A switch the line cannot hold whole
    // stands nowhere: its choices are named in the row's menu. The first pass runs before the
    // plan reserves that line, so it also steps the column's body down past it.
    if primary_line || tabs_line {
        let y0 = if two_lines { row.y1 } else { header.y1 };
        // The room the primary's words take at the line's trailing end, which the switch leaves.
        let main = main_action.filter(|_| primary_line);
        let main_w = if main.is_some() { primary_words } else { 0.0 };
        let line_end = g.line_trail(column, m).max(line_lead);
        if let Some(main) = main {
            let (_, _, h) = items[main];
            let h = h.min(line);
            if let Some(slot) = placed.get_mut(items[main].0) {
                *slot = Some(Rect::new(
                    line_end - main_w,
                    y0 + (line - h) / 2.0,
                    line_end,
                    y0 + (line + h) / 2.0,
                ));
            }
        }
        if let Some(tabs) = tabs.filter(|_| tabs_line) {
            let (part, _, _) = items[tabs];
            // The line under the row runs to the window's edge: the window's own buttons stand
            // on the row alone. The switch takes that room, less the primary's words where they
            // stand at its trailing end: each choice stands whole in it.
            let room = (line_avail - if main.is_some() { main_w + gap } else { 0.0 }).max(0.0);
            let rect = if switch_in_menu {
                Rect::ZERO
            } else {
                let (_, h) = measure(ctx, part, Some(room))?;
                let h = h.min(line);
                Rect::new(
                    line_lead,
                    y0 + (line - h) / 2.0,
                    line_lead + room,
                    y0 + (line + h) / 2.0,
                )
            };
            if let Some(slot) = placed.get_mut(part) {
                *slot = Some(rect);
            }
        }
        if !two_lines && (primary_line || !switch_in_menu) {
            for moved in [Part::Body(column), Part::Filter, Part::Controls] {
                if moved == Part::Filter && g.filter_column(inputs) != Some(column) {
                    continue;
                }
                if moved == Part::Controls && column != Column::Overview {
                    continue;
                }
                if let Some(index) = index_of(moved)
                    && let Some(Some(rect)) = placed.get_mut(index)
                    && *rect != Rect::ZERO
                {
                    // The measured header wrapped after the initial plan. The
                    // body gives up a line at its top and keeps its bottom edge.
                    if moved == Part::Body(column) {
                        rect.y0 = (rect.y0 + line).min(rect.y1);
                    } else {
                        rect.y0 += line;
                        rect.y1 += line;
                    }
                }
            }
        }
    }
    if let Some(index) = more {
        let rect = match more_size {
            Some((_, (mw, mh))) => {
                let mw = mw.min(m.chip);
                let mh = mh.min(m.chip);
                centred(x.min(trail - mw).max(lead), mw, mh)
            }
            None => Rect::ZERO,
        };
        if let Some(slot) = placed.get_mut(index) {
            *slot = Some(rect);
        }
    }
    drop(fits);

    if let Some(index) = index_of(Part::Leading(column)) {
        let end = if total > 0.0 { actions_x0 - gap } else { trail };
        // With only a leading toolbar beside the window controls, spend
        // the column gutters before squeezing its last square (More).
        // Never borrow space from Back, a toggle, a title or any action.
        let band = g.actions_band(column);
        let room = (end - start).max(0.0);
        let (start, spare) = if room < line
            && total <= 0.0
            && start <= lead
            && g.back_column != Some(column)
            && g.toggle_column != Some(column)
        {
            let width = line.min(band.width()).max(room);
            (band.x0 + (band.width() - width) * 0.5, width)
        } else {
            (start, room)
        };
        // Leave a continuous patch of the window bar to lift the document.
        // Give it back on narrow panes before displacing the primary tools.
        let spare = if toolbar && column == Column::Content && g.window_controls.width() > 0.0 {
            spare - (spare - 5.0 * line).clamp(0.0, line)
        } else {
            spare
        };
        let (lw, lh) = measure(ctx, index, Some(spare))?;
        if let Some(slot) = placed.get_mut(index) {
            // A standalone percentage-width control such as Breadcrumb
            // has a line height but no intrinsic width. Give it the same
            // remaining space as a view supplied through the leading slot.
            let width = if column == Column::Content
                && (inputs.content_control || (lw == 0.0 && lh > 0.0))
            {
                spare
            } else {
                lw.min(spare)
            };
            *slot = Some(centred(start, width, lh));
        }
    }
    let placed_at = |index: usize| placed.get(index).copied().flatten().unwrap_or(Rect::ZERO);
    if avail > 0.0 {
        let (needs, has, free) = match title {
            Some((index, width, tw, _)) => {
                let rect = placed_at(index);
                let next = [Part::Leading(column), Part::More(column)]
                    .into_iter()
                    .filter_map(index_of)
                    .chain((0..items.len()).filter_map(|i| index_of(Part::Action(column, i))))
                    .map(placed_at)
                    .map(|part| part.x0)
                    .filter(|x0| *x0 >= rect.x1 - 0.5)
                    .fold(trail, f64::min);
                // The width beside the title it could take: what stands before its neighbour's
                // gap, never the gap the row keeps between two neighbours.
                (tw, width, (next - rect.x1 - gap).max(0.0))
            }
            None => (0.0, 0.0, 0.0),
        };
        publish(
            inputs,
            column,
            Some(super::HeaderRowFacts {
                title_needs: needs,
                title_has: has,
                free_beside_title: free,
                // An action keeps a label only where it stands in the row saying words it
                // could drop for its icon: a row whose actions all wait in its menu keeps none.
                // The app's primary action is no such label: its words are what the row is for,
                // so its label never counts against the title.
                labelled_action: standing.iter().any(|&index| {
                    Some(index) != worded
                        && widths.get(index).copied().unwrap_or(0.0)
                            > compact.get(index).copied().unwrap_or(0.0) + 0.5
                }),
                // The primary stands in the row, on the line under it, or in the row's menu,
                // which runs it: either way the row did not drop it. A control stands wherever
                // the row keeps it (the menu could run none), so one that does not stand was
                // dropped, and a strip the app hosts stands wherever the row's buttons do.
                primary_shown: words.or(primary).is_none_or(|names| {
                    standing.contains(&names)
                        || (primary_line && Some(names) == main_action)
                        || (tabs_line && Some(names) == tabs)
                        || (!controls.contains(&names)
                            && !strips.get(names).copied().unwrap_or(false))
                }),
            }),
        );
    }
    Ok(())
}

/// A window's bar narrower than this asks its title for the short form a header names: under
/// it the title's words and the app's primary no longer stand together.
const NARROW_BAR: f64 = 400.0;

/// The room a header row leaves its title for the actions it stands whatever the space: each
/// forced action's width and the gaps between them, and the overflow button's room only where
/// some action waits in it. A row that stands every action it keeps leaves the title the room
/// the button would have taken rather than cutting the title short of it.
fn forced_row_floor(
    forced: &[(usize, f64)],
    primary_keep: usize,
    strips: &[bool],
    gap: f64,
    more_w: f64,
) -> f64 {
    let mut stands = vec![false; strips.len()];
    for slot in stands.iter_mut().take(primary_keep) {
        *slot = true;
    }
    for (index, _) in forced {
        if let Some(slot) = stands.get_mut(*index) {
            *slot = true;
        }
    }
    for (index, hosted) in strips.iter().enumerate() {
        if *hosted && let Some(slot) = stands.get_mut(index) {
            *slot = true;
        }
    }
    let more = if stands.iter().any(|shown| !*shown) {
        gap + more_w
    } else {
        0.0
    };
    forced.iter().map(|(_, width)| *width).sum::<f64>()
        + gap * f64_of_usize(forced.len().saturating_sub(1))
        + gap
        + more
}

/// The widths a header row weighs what gives way by, each at the least it stands in: the title's
/// whole words, the primary action's words, the view switch's whole choices, each other action at
/// its narrowest, and the row's menu where it stands whatever the row holds. A part the row does
/// not have is `0`.
struct RowWidths<'a> {
    title: f64,
    primary: f64,
    icon: Option<f64>,
    switch: f64,
    /// The least width the switch shows every choice in, which a line of its own must give it.
    switch_least: f64,
    others: &'a [f64],
    menu: f64,
    gap: f64,
}

/// Where a header's view switch stands: in the row, on the line under it at its choices' whole
/// width, or nowhere, its choices named in the row's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwitchPlace {
    Row,
    Line,
    Menu,
}

/// What a header row gives way with ([`give_way`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GiveWay {
    primary_line: bool,
    /// Whether the primary stands in the row at its icon width.
    primary_icon: bool,
    switch: SwitchPlace,
}

/// What gives way in a header row `avail` wide, whose line under it is `line` wide, first to
/// last: the primary action moves to the line under the row where the row cannot hold everything;
/// then the view switch moves to that line where the row still cannot, and waits in the row's
/// menu where the line cannot hold its whole choices beside the primary. What else the row cannot
/// hold after that folds into its menu ([`shown_in_row`]).
fn give_way(row: &RowWidths<'_>, avail: f64, line: f64) -> GiveWay {
    let fits = |primary: f64, switch: f64| {
        let mut used = 0.0;
        for width in [row.title, primary, switch, row.menu]
            .into_iter()
            .chain(row.others.iter().copied())
        {
            if width > 0.0 {
                if used > 0.0 {
                    used += row.gap;
                }
                used += width;
            }
        }
        used <= avail + 0.5
    };
    let primary_line = row.primary > 0.0 && !fits(row.primary, row.switch);
    // With no view switch, keep the header on one line if the primary
    // has a compact face and every control still fits at its touch size.
    if primary_line
        && row.switch <= 0.0
        && row.icon.is_some_and(|icon| icon > 0.0 && fits(icon, 0.0))
    {
        return GiveWay {
            primary_line: false,
            primary_icon: true,
            switch: SwitchPlace::Row,
        };
    }
    let left = if primary_line { 0.0 } else { row.primary };
    let beside = |width: f64| row.switch_least <= line - width + 0.5;
    let (switch, primary_line, primary_icon) = if row.switch <= 0.0 || fits(left, row.switch) {
        (SwitchPlace::Row, primary_line, false)
    } else if beside(if primary_line {
        row.primary + row.gap
    } else {
        0.0
    }) {
        (SwitchPlace::Line, primary_line, false)
    } else if primary_line && beside(0.0) {
        // The switch keeps the line to itself, its choices whole. The primary goes back to the
        // row with its words where the row holds them beside the title and the menu, and at its
        // icon only where it does not; the row's other buttons fold into its menu to leave it
        // room.
        (SwitchPlace::Line, false, !fits(row.primary, 0.0))
    } else {
        (SwitchPlace::Menu, primary_line, false)
    };
    GiveWay {
        primary_line,
        primary_icon,
        switch,
    }
}

/// How many of a header's `count` actions stand from its start, as its menu counts them, where
/// `row` is each action the row itself stands (its index and its width, in the row's order) and
/// the others stand on the line under it: those `band` holds beside the row's menu, `more` wide
/// with its gap, by the toolkit's one overflow rule. An action on the line under the row takes
/// none of the row's room, and a menu that stands whatever folds (`menu_stands`: the app's own
/// rows, or the view switch's choices) takes its room before any action does.
fn shown_in_row(
    row: &[(usize, f64)],
    count: usize,
    band: f64,
    gap: f64,
    more: f64,
    menu_stands: bool,
) -> usize {
    let widths = row.iter().map(|(_, width)| *width);
    let fits = if menu_stands {
        tilo_ui::widget::plan_overflow((band - more).max(0.0), widths, gap, 0.0)
    } else {
        tilo_ui::widget::plan_overflow(band, widths, gap, more)
    };
    row.get(fits).map_or(count, |(index, _)| *index)
}

/// What a header row too narrow for its buttons keeps: the app's primary action and each control
/// that cannot fold what it holds (a window's mark, a view switch), at the narrow width each
/// takes. `controls` is each control's index, the width it asks (its narrow form where it has
/// one) and whether it folds its own commands (a strip the app hosts, a toolbar). The primary
/// keeps its words; beside it the controls stand in the row's order, each at the least width it
/// asked for. A control the row has no room for is not squeezed: it waits in the row's menu,
/// which runs it, and the controls after it wait there too.
fn short_row_keeps(
    primary: Option<(usize, f64)>,
    controls: &[(usize, f64, bool)],
    avail: f64,
    more_w: f64,
    gap: f64,
) -> Vec<(usize, f64)> {
    let mut kept: Vec<(usize, f64)> = Vec::new();
    if let Some((index, width)) = primary.filter(|(_, width)| *width > 0.0) {
        kept.push((index, width));
    }
    // The row's menu keeps its room whether or not an action of this row waits in it: the menu
    // stands for the row's own, and one more action in it costs nothing more.
    let reserved = if more_w > 0.0 { gap + more_w } else { 0.0 };
    let mut total = kept.iter().map(|(_, width)| *width).sum::<f64>();
    let mut closed = false;
    for (index, width, folds_itself) in controls {
        if closed || *folds_itself || *width <= 0.0 || kept.iter().any(|(held, _)| held == index) {
            continue;
        }
        let next = total + gap + *width + reserved;
        if next > avail + 0.5 {
            // The row stops showing here: this control and those after it wait in the menu.
            closed = true;
            continue;
        }
        kept.push((*index, *width));
        total += gap + *width;
    }
    kept.sort_unstable_by_key(|(index, _)| *index);
    kept
}

#[cfg(test)]
mod tests {
    use super::{
        GiveWay, RowWidths, SwitchPlace, forced_row_floor, give_way, short_row_keeps, shown_in_row,
    };

    /// A phone's shelf row: a 46-point title, *Add a book* the primary, a 259-point switch of the
    /// library's views, *Sort* 96 points and *Hide finished* 48, and the row's 48-point menu, in
    /// the 228 points a 320-point window leaves of its buttons and the 288 of the line under.
    const SHELF: [f64; 2] = [96.0, 48.0];

    fn shelf(avail: f64, line: f64) -> GiveWay {
        give_way(
            &RowWidths {
                title: 46.0,
                primary: 116.0,
                icon: Some(48.0),
                switch: 259.0,
                switch_least: 259.0,
                others: &SHELF,
                menu: 0.0,
                gap: 8.0,
            },
            avail,
            line,
        )
    }

    #[test]
    fn compose_keeps_one_header_line_when_the_icon_fits_beside_search() {
        let mut inbox = RowWidths {
            title: 40.0,
            primary: 132.0,
            icon: Some(48.0),
            switch: 0.0,
            switch_least: 0.0,
            others: &[48.0],
            menu: 48.0,
            gap: 8.0,
        };
        let compact = give_way(&inbox, 220.0, 288.0);
        assert!(compact.primary_icon && !compact.primary_line);
        let wide = give_way(&inbox, 380.0, 448.0);
        assert!(!wide.primary_icon && !wide.primary_line);
        assert!(give_way(&inbox, 180.0, 248.0).primary_line);
        inbox.icon = None;
        assert!(give_way(&inbox, 220.0, 288.0).primary_line);
    }

    /// At 320 points the row cannot hold everything and the line under it cannot hold the
    /// switch's whole choices beside *Add a book*: the switch takes that line to itself, the
    /// primary goes back to the row at its 48-point icon, and the title stands whole beside it
    /// and the menu. *Sort* and *Hide finished* fold into the menu to leave the primary its
    /// room; nothing stands cut.
    #[test]
    fn a_phone_row_folds_what_it_cannot_hold_and_cuts_nothing() {
        let line_only = GiveWay {
            primary_line: false,
            primary_icon: true,
            switch: SwitchPlace::Line,
        };
        assert_eq!(shelf(228.0, 288.0), line_only, "at 320 points");
        assert_eq!(shelf(298.0, 358.0), line_only, "at 390 points");
        // The primary at its icon, then Sort and Hide finished; the switch (3) is on the line.
        let band = 228.0 - 46.0 - 8.0;
        let row = [(0, 48.0), (1, SHELF[0]), (2, SHELF[1])];
        // The menu stands for the actions the app keeps in it, so it takes its room first.
        let shown = shown_in_row(&row, 4, band, 8.0, 8.0 + 48.0, true);
        assert_eq!(
            shown, 1,
            "the primary stands and the buttons wait in the menu"
        );
        let standing = 46.0 + 8.0 + 48.0 + 8.0 + 48.0;
        assert!(
            standing <= 228.0,
            "the title, the primary and the menu fit whole"
        );
        // At 390 points the wider band holds Sort beside the primary as well.
        assert_eq!(
            shown_in_row(&row, 4, 298.0 - 54.0, 8.0, 8.0 + 48.0, true),
            2
        );
        // A line too narrow for the switch's whole choices even alone sends them to the menu,
        // and the primary keeps its words on the line.
        assert_eq!(
            shelf(168.0, 228.0),
            GiveWay {
                primary_line: true,
                primary_icon: false,
                switch: SwitchPlace::Menu,
            }
        );
    }

    /// A wider row never shows less than a narrower one: the switch leaves the menu for a line
    /// of its own, then the primary's words join it there, then the switch returns to the row,
    /// then the primary; and no width puts back in the menu what a narrower one stood.
    #[test]
    fn a_wider_row_never_shows_less() {
        let rank = |given: GiveWay| match (given.switch, given.primary_line, given.primary_icon) {
            (SwitchPlace::Menu, _, _) => 0,
            (SwitchPlace::Line, false, true) => 1,
            (SwitchPlace::Line, true, _) => 2,
            (SwitchPlace::Row, true, _) => 3,
            (SwitchPlace::Row, false, false) => 4,
            other => panic!("no such row: {other:?}"),
        };
        let mut last = 0;
        let mut last_shown = 0;
        for width in 200..1400 {
            let avail = f64::from(width) - 92.0;
            let given = shelf(avail, f64::from(width) - 32.0);
            let now = rank(given);
            assert!(
                now >= last,
                "at {width} points the row gave way more than narrower: {given:?}"
            );
            last = now;
            let band = avail - 46.0 - 8.0;
            let shown = shown_in_row(&[(1, SHELF[0]), (2, SHELF[1])], 4, band, 8.0, 56.0, true);
            assert!(shown >= last_shown, "at {width} points the row folded more");
            last_shown = shown;
        }
        assert_eq!(last, 4, "a desktop row holds everything");
    }

    /// A control the row cannot hold waits in the row's menu rather than shrinking: the primary
    /// keeps its words, every control beside it stands at the narrow width it asked for, and the
    /// first that does not fit leaves the row for the menu with those after it.
    #[test]
    fn a_control_too_wide_for_the_row_waits_in_its_menu_unshrunk() {
        // The primary's 90, gaps of 8, a picker's 62, a mark's 48 and the row's menu's 48.
        let controls = [(1, 62.0, false), (2, 48.0, false)];
        assert_eq!(
            short_row_keeps(Some((0, 90.0)), &controls, 272.0, 48.0, 8.0),
            [(0, 90.0), (1, 62.0), (2, 48.0)],
            "a row with the room stands it all"
        );
        assert_eq!(
            short_row_keeps(Some((0, 90.0)), &controls, 271.0, 48.0, 8.0),
            [(0, 90.0), (1, 62.0)],
            "the mark waits in the menu whole, never squeezed under its 48"
        );
    }

    /// A row that stands all its actions leaves the title the room the overflow button would
    /// have taken; one that leaves an action waiting keeps that button's room.
    #[test]
    fn a_forced_row_reserves_the_more_button_only_for_actions_that_wait_in_it() {
        let forced = [(0, 76.0), (1, 80.0)];
        assert_eq!(
            forced_row_floor(&forced, 0, &[false, false], 8.0, 48.0),
            172.0,
            "two forced actions and the gaps between them, with no overflow button"
        );
        assert_eq!(
            forced_row_floor(&forced, 0, &[false, false, false], 8.0, 48.0),
            228.0,
            "a third action waits in the menu, so its button keeps its room"
        );
    }

    /// The row the architecture review found: a column 296 px wide whose second action is a
    /// hosted control asking 256 px, beside the app's primary action at its icon, a window's
    /// change mark and the overflow button. The primary and the mark keep their places; the
    /// wide hosted control gives way and folds what it holds, and what stands fits beside More.
    #[test]
    fn a_short_row_keeps_its_primary_and_mark_and_folds_a_wide_hosted_control() {
        let kept = short_row_keeps(
            Some((0, 32.0)),
            &[(1, 256.0, true), (2, 16.0, false)],
            296.0,
            32.0,
            8.0,
        );
        let indices: Vec<usize> = kept.iter().map(|(index, _)| *index).collect();
        assert_eq!(
            indices,
            vec![0, 2],
            "the primary and the mark stand, and a hosted control folds its own commands"
        );
        let total: f64 = kept.iter().map(|(_, width)| *width).sum::<f64>() + 8.0 + 32.0;
        assert!(
            total <= 296.0 + 0.5,
            "what stands fits beside the overflow button: {total}"
        );
    }
}
