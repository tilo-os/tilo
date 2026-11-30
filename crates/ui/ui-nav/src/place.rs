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
    let m = &inputs.metrics;
    // A row whose view switch stands on the line under it is twice the row's height: the title
    // and the actions stand in the first line, the switch in the second.
    let line = header.height().min(m.header);
    let two_lines = header.height() > line + 0.5;
    let row = Rect::new(header.x0, header.y0, header.x1, header.y0 + line);
    let cy = row.center().y;
    let lead = g.lead_end(column, m);
    let trail = g.trail_start(column, m).max(lead);
    let avail = trail - lead;
    let gap = m.gap;
    let centred = |x0: f64, w: f64, h: f64| -> Rect {
        let h = h.min(row.height()).max(0.0);
        Rect::new(x0, cy - h / 2.0, x0 + w.max(0.0), cy + h / 2.0)
    };

    // What the title says, measured once here (which also finds the least width its words read
    // in), since whether the row gives it room decides which of its actions stand beside it.
    let measured_title = match index_of(Part::Title(column)) {
        Some(index) => {
            let (tw, th) = measure(ctx, index, None)?;
            Some((index, tw, th))
        }
        None => None,
    };
    let title_whole = measured_title.map_or(0.0, |(_, tw, _)| tw);

    let count = inputs.actions.get(ci).copied().unwrap_or(0);
    let mut items: Vec<(usize, f64, f64)> = Vec::with_capacity(count);
    let mut strips: Vec<bool> = Vec::with_capacity(count);
    for i in 0..count {
        if let Some(index) = index_of(Part::Action(column, i)) {
            let widget = ctx.widget(index);
            let strip = widget.is_some_and(super::hosted_toolbar);
            let control = widget.is_some_and(|action| {
                (super::button_of(action).is_none() || super::change_mark(action))
                    && !super::link_action(action)
            });
            let (w, h) = measure(ctx, index, Some(avail))?;
            // A control the row cannot fold (a File menu) stands at least the row's own square: a
            // bound narrower than its button would cut the button the row stands, and a press
            // would land on the column behind it.
            let w = if control { w.max(m.chip) } else { w };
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
        fit.compact_now.resize(items.len(), false);
        fit.full.resize(items.len(), None);
    }
    let mut full = Vec::with_capacity(items.len());
    let mut compact = Vec::with_capacity(items.len());
    for (i, (index, w, _)) in items.iter().enumerate() {
        let capable = fit.capable.get(i).copied().unwrap_or(false);
        let now = fit.compact_now.get(i).copied().unwrap_or(false);
        if capable && now {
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
    // The primary action keeps its words whatever room the row has: where they and the view
    // switch's whole width do not fit together — with the title the row would otherwise name —
    // the switch stands on the line under the row.
    let worded = fit.words;
    let tabs_line = if !inputs.actions_listed
        && let (Some(tabs), Some(worded)) = (tabs, worded)
    {
        let pair =
            full.get(worded).copied().unwrap_or(0.0) + full.get(tabs).copied().unwrap_or(0.0) + gap;
        pair > avail + 0.5 || (title_whole > 0.0 && pair + gap + title_whole > avail + 0.5)
    } else {
        false
    };
    // The app's primary action keeps its whole words: where the row cannot hold them and the
    // controls it cannot fold beside the window's controls — its title gone first — it stands on
    // the line under the row, with the view switch where that line holds both.
    let main_action = worded.or(fit.primary);
    let beside_primary =
        |index: usize| Some(index) != main_action && (Some(index) != tabs || !tabs_line);
    let line_controls: Vec<usize> = fit
        .controls
        .iter()
        .copied()
        .filter(|index| beside_primary(*index) && Some(*index) != more)
        .collect();
    let controls_width: f64 = line_controls
        .iter()
        .map(|index| full.get(*index).copied().unwrap_or(0.0))
        .sum::<f64>()
        + gap * f64_of_usize(line_controls.len());
    let more_room = if more_control.is_some() || inputs.app_menu {
        gap + more_w
    } else {
        0.0
    };
    // The row's menu keeps its room beside the primary: where the two cannot stand together, the
    // primary takes the line under the row rather than standing under the menu's own button. A
    // row whose menu leaves for that line with the view switch charges the primary nothing for it.
    let menu_beside = if tabs_line || more_control.is_none() {
        0.0
    } else {
        gap + more_w
    };
    // What gives way, first to last: the primary action takes the line under the row before the
    // column loses its title. A title stands whole beside the primary while the two fit; where
    // they do not, the primary moves down, and only a title the row cannot hold whole even alone
    // goes away. An action the row merely stands first is no primary: a mark or a control keeps
    // its place in the row, narrowed to its face, rather than taking a line of its own. Where the
    // view switch already gave way to the line under the row, the title is what the row sheds:
    // moving the primary down too would crowd the switch's line without naming the column.
    let primary_line = !inputs.actions_listed
        && worded.is_some_and(|main| {
            let beside = full.get(main).copied().unwrap_or(0.0) + controls_width + menu_beside;
            beside > avail + 0.5
                || (!tabs_line && title_whole > 0.0 && beside + gap + title_whole > avail + 0.5)
        });
    fit.primary_line = primary_line;
    // The row's menu stands beside the primary where the two fit the row together; else it
    // stands at the end of the line under the row, beside the view switch, which leaves it room.
    let menu_below = !inputs.actions_listed
        && tabs_line
        && !primary_line
        && main_action.is_some_and(|main| {
            full.get(main).copied().unwrap_or(0.0) + controls_width + more_room > avail + 0.5
        });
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
        if more_control.is_some() && !menu_below && (rest || inputs.app_menu) {
            width += if width > 0.0 { gap + more_w } else { more_w };
        }
        width
    };
    // The actions the row never gives up: those, every control it hosts, and those before them.
    // The view switch is one whatever line it stands on, so the row's menu never names it.
    let controls: Vec<usize> = fit.controls.clone();
    // The buttons before the app's primary action stand, since a row stands its controls from
    // the start, and the primary itself never leaves the row.
    let primary_keep = if inputs.actions_listed {
        0
    } else {
        fit.primary.map_or(0, |primary| primary + 1)
    };
    // The actions the row never gives up: those, every control it hosts, and those before them.
    let never = if inputs.actions_listed {
        0
    } else {
        let control = controls.last().map_or(0, |control| control + 1);
        primary_keep.max(control).min(items.len())
    };
    // A column too narrow to hold even those keeps none of them in its row: what it cannot stand
    // waits in the row's menu, rather than spilling past the column's own edge.
    let must = if trailing(&compact, never) <= avail {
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
        let primary = fit.words.and_then(|worded| {
            let width = full.get(worded).copied().unwrap_or(0.0);
            (width > 0.0).then_some((worded, width))
        });
        let mut row_controls: Vec<(usize, f64, bool)> = Vec::with_capacity(controls.len());
        for control in &controls {
            if Some(*control) == tabs && tabs_line {
                continue;
            }
            let Some((part, natural, _)) = items.get(*control) else {
                continue;
            };
            let hosted = ctx.widget(*part).is_some_and(super::hosted_toolbar);
            let narrow = ctx
                .widget(*part)
                .and_then(|widget| {
                    tilo_ui_base::widget::capability::capability::<
                        dyn tilo_ui_base::widget::capability::Narrows,
                    >(widget)
                })
                .and_then(|narrows| narrows.narrow_width());
            row_controls.push((*control, narrow.unwrap_or(*natural), hosted));
        }
        forced = short_row_keeps(primary, &row_controls, avail, more_w, gap);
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
    let least = measured_title.map_or(0.0, |(index, _, _)| {
        ctx.widget(index)
            .and_then(|widget| widget.as_any())
            .and_then(|any| any.downcast_ref::<super::header_parts::HeaderTitle>())
            .map_or(0.0, super::header_parts::HeaderTitle::least_width)
    });
    if let Some((index, tw, th)) = measured_title {
        let floor = if let Some(forced) = &forced {
            forced_row_floor(forced, primary_keep, &strips, gap, more_w)
        } else {
            // The primary's words are room the title must leave, though no decision above counted
            // them: a row that sized the title against the icon the primary could show lays the
            // title over the words the row stands. One that stands under the row leaves the title
            // the row's room.
            let floor = trailing(&compact, must)
                // The row's menu stands in the row, and the title leaves it its room even where
                // the actions above were counted without it.
                + if more_control.is_some() && !menu_below {
                    gap + more_w
                } else {
                    0.0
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
    let band = (trail - start).max(0.0);

    // The title is cut short only once every action has given what it can: where the row leaves it
    // nothing at all, its buttons show their icons rather than their words.
    let title_starved = title.is_some_and(|(_, width, words, _)| words > 0.5 && width <= 0.5);
    // The form the row stands in: every action's words where they fit, else the secondary ones as
    // icons with the primary saying its words, else the primary alone, else all as icons.
    let words = fit.words.filter(|words| *words < kept);
    let (use_compact, words_labelled, shown) = if forced.is_some() {
        // The primary and the controls stand, the primary at its icon: every other button waits
        // in the menu.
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
        let fits = tilo_ui::widget::plan_overflow(band, compact.iter().copied(), gap, gap + more_w);
        (true, false, fits.min(kept).max(must).max(primary_keep))
    };
    // What the row never gives up stands, whatever form it settled on: the primary and the
    // control it hosts keep their place in the row.
    let mut shown = shown.max(must);
    // A title the row first gave no width at all is never left unnamed for actions that could
    // wait in the row's menu: those that do not fit beside the least width its words read in fold
    // there, so the column keeps the title it has.
    if title_starved && least > 0.0 && !tabs_line {
        let room = (band - least - gap).max(0.0);
        let beside =
            tilo_ui::widget::plan_overflow(room, compact.iter().copied(), gap, gap + more_w);
        shown = shown.min(beside).max(must);
    }
    // What each action takes: the row's narrower width, but for the primary where it says its words.
    let mut widths: Vec<f64> = (0..items.len())
        .map(|i| {
            if Some(i) == worded {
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
    fit.words_labelled = worded.is_some();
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
    // A view switch on the line under the row that cannot hold every view whole in the room the
    // line leaves it names the rest in the row's one overflow: that button must stand for them
    // even where every action of the row itself fits, and it takes the room the line leaves.
    let line_avail = (g.line_trail(column, m) - lead).max(0.0);
    let main_on_line = main_action.filter(|_| primary_line);
    let line_kept = if let Some(main) = main_on_line {
        full.get(main).copied().unwrap_or(0.0) + gap
    } else if menu_below {
        gap + more_w
    } else {
        0.0
    };
    let line_room = (line_avail - line_kept).max(0.0);
    let tabs_wide = tabs_line
        && tabs.is_some_and(|tabs| full.get(tabs).copied().unwrap_or(0.0) > line_room + 0.5);
    // The app's own rows keep the More standing even where every action fits: one More per
    // window, the app's rows behind it.
    let more_size = match (overflow || inputs.app_menu || tabs_wide, more_control) {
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
    if let Some((_, (mw, _))) = more_size
        && !menu_below
    {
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
                    && Some(*index) != primary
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
    let status_row = column == g.status_column() && inputs.status_action;
    if let Some((index, width, tw, th)) = title {
        let end = if total > 0.0 { actions_x0 - gap } else { trail };
        let spare = (end - lead).clamp(0.0, avail);
        // A title that says nothing — the page shows its own heading, or edits it in a field —
        // takes no room at all: the row keeps none of it, and the page names itself.
        let opens = tw > 0.5 && (width > 0.0 || spare + 0.5 >= tw);
        if opens && spare > width + 0.5 {
            let takes = if status_row { tw.min(spare) } else { spare };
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
    // The line under the row holds the primary action's words and the view switch's width where
    // the row could not: the switch from the line's leading end, the primary at its trailing end,
    // and the row's menu in the row above. The first pass runs before the plan reserves that
    // line, so it also steps the column's body down past it.
    if primary_line || tabs_line {
        let y0 = if two_lines { row.y1 } else { header.y1 };
        // The room the primary's words take at the line's trailing end, which the switch leaves.
        let main = main_action.filter(|_| primary_line);
        let main_w = main.map_or(0.0, |main| full.get(main).copied().unwrap_or(0.0));
        let line_end = g.line_trail(column, m).max(lead);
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
            // stand at its trailing end and the row's menu where it stands there too.
            let line_avail = (g.line_trail(column, m) - lead).max(0.0);
            let kept = if main.is_some() {
                main_w + gap
            } else if menu_below {
                gap + more_w
            } else {
                0.0
            };
            // The switch takes the line's whole width: each choice stands whole in it, and the
            // row's menu names the ones the line truly cannot hold.
            let room = (line_avail - kept).max(0.0);
            let (_, h) = measure(ctx, part, Some(room))?;
            let w = room;
            let h = h.min(line);
            if let Some(slot) = placed.get_mut(part) {
                *slot = Some(Rect::new(
                    lead,
                    y0 + (line - h) / 2.0,
                    lead + w,
                    y0 + (line + h) / 2.0,
                ));
            }
        }
        if !two_lines {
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
                    rect.y0 += line;
                    rect.y1 += line;
                }
            }
        }
    }
    if let Some(index) = more {
        let rect = match more_size {
            // The switch's line keeps the room the primary's words take: the row's menu stands
            // at its trailing end, under the row, rather than over the action that fills it.
            Some((_, (mw, mh))) if menu_below => {
                let y0 = if two_lines { row.y1 } else { header.y1 };
                let h = mh.min(line);
                let end = g.line_trail(column, m).max(lead);
                Rect::new(end - mw, y0 + (line - h) / 2.0, end, y0 + (line + h) / 2.0)
            }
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
        let spare = (end - start).max(0.0);
        let (lw, lh) = measure(ctx, index, Some(spare))?;
        if let Some(slot) = placed.get_mut(index) {
            *slot = Some(centred(start, lw.min(spare), lh));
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
    use super::{forced_row_floor, short_row_keeps};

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
