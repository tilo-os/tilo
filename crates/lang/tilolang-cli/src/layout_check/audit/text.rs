//! Text that does not fit what layout gave it: a widget's own measurement read against its
//! box while walking the tree, one widget at a time, and every box a widget paints text into
//! read against the text it holds, so rows laid out and cut off are found rather than read as
//! a line that never had anything to say.

use tilo_ui_base::widget::Widget;
use ui::kurbo::Rect;

use super::{EPSILON, Kind, Problem, has_area, size};

/// Text whose widget needs more room than layout gave it: taller at its width than its box, or with
/// a word wider than its box.
pub fn clipped_text(
    root: &mut dyn Widget,
    text: &mut tilo_ui_base::TextRenderer,
    viewport: (u32, u32),
) -> Vec<Problem> {
    let mut out = Vec::new();
    let clip = Rect::new(0.0, 0.0, f64::from(viewport.0), f64::from(viewport.1));
    measure_walk(root, &mut Vec::new(), clip, None, text, &mut out);
    out
}

/// How much room beside a title is room it should have taken: more than the widest gap two
/// neighbours in a header keep from each other.
const TITLE_ROOM: f64 = 24.0;

/// Whether a title that says `needs` wide is cut off in `has`, while `free` stands empty beside
/// it in its row: room that, with what the title keeps, would have shown it whole. A title the
/// row has no room for folds away rather than standing as a stray ellipsis, so room too short
/// for it is no fault.
pub(super) fn title_cut_with_room(needs: f64, has: f64, free: f64) -> bool {
    needs > has + EPSILON && free > TITLE_ROOM && free + has + EPSILON >= needs
}

/// What is wrong with one header row, as the shell laid it out: a title cut off while an action in
/// the row kept a label it could have shown as its icon, a title cut off with room left empty
/// beside it, a title cut to an ellipsis alone, or a row that kept its menu but not the app's
/// primary action.
pub(super) fn header_row_problem(row: &tilo_ui_base::widget::HeaderRowLayout) -> Option<String> {
    let needs = f64::from(row.title_needs);
    let has = f64::from(row.title_has);
    let free = f64::from(row.free_beside_title);
    if !row.primary_shown {
        return Some(format!(
            "the {} column's row keeps its menu but not its primary action",
            row.column
        ));
    }
    // A title cut shorter than its first letter and an ellipsis says nothing: the column reads
    // as an ellipsis alone, and no room left empty beside it is needed to tell it from
    // another window's.
    if !row.title_opens {
        return Some(format!(
            "the {} column's title reads as an ellipsis alone: it has {has:.0} of the {needs:.0} \
             it says",
            row.column
        ));
    }
    if needs <= has + EPSILON {
        return None;
    }
    if title_cut_with_room(needs, has, free) && row.room_reads {
        return Some(format!(
            "the {} column's title says {needs:.0} wide, has {has:.0}, with {free:.0} free beside it",
            row.column
        ));
    }
    row.labelled_action.then(|| {
        format!(
            "the {} column's title says {needs:.0} wide, has {has:.0}, beside actions keeping \
             labels they could show as icons",
            row.column
        )
    })
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "window-space sizes narrowed for taffy; never near f32::MAX"
)]
fn measure_walk(
    widget: &mut dyn Widget,
    keys: &mut Vec<String>,
    clip: Rect,
    room: Option<f64>,
    text: &mut tilo_ui_base::TextRenderer,
    out: &mut Vec<Problem>,
) {
    let pushed = widget
        .test_id()
        .map(|id| keys.push(id.to_owned()))
        .is_some();
    measure_one(widget, keys, clip, room, text, out);
    cut_text(widget, keys, text, out);
    selection_lifts(widget, keys, out);
    chevrons_on_their_lines(widget, keys, out);
    prompt_fits(widget, keys, out);
    let inner = widget
        .child_clip_rect()
        .map_or(clip, |child| clip.intersect(child));
    // A row's width is the room its labels could have had: one laid out narrower than its own
    // words while the row stands wider is a row that squeezed it rather than moved it down.
    let room = if widget.name() == super::LINE {
        Some(widget.get_rect().width())
    } else {
        room
    };
    for child in widget.children_mut() {
        measure_walk(child, keys, inner, room, text, out);
    }
    if pushed {
        keys.pop();
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "window-space sizes narrowed for taffy; never near f32::MAX"
)]
fn measure_one(
    widget: &mut dyn Widget,
    keys: &[String],
    clip: Rect,
    room: Option<f64>,
    text: &mut tilo_ui_base::TextRenderer,
    out: &mut Vec<Problem>,
) {
    use ui::taffy::{AvailableSpace, Size};
    let own = widget.get_rect();
    if has_area(own) && !has_area(own.intersect(clip)) {
        return;
    }
    if widget.name() == "Text" && has_area(own) {
        let width = own.width() as f32;
        let tall = widget.measure(
            Size {
                width: Some(width),
                height: None,
            },
            Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::MaxContent,
            },
            text,
        );
        // What it needs with room to break anywhere: a text that asks for more than its box even
        // then keeps its words whole and is cut off, where a text that breaks them says its
        // longest word's width at the narrowest instead.
        let tight = widget.measure(
            Size {
                width: None,
                height: None,
            },
            Size {
                width: AvailableSpace::Definite(1.0),
                height: AvailableSpace::MaxContent,
            },
            text,
        );
        // The widest word it holds: laid out for its narrowest (no width at all), text keeps its
        // words whole, so the width it asks for there is the longest of them. Given any room at
        // all it breaks a word that does not fit anywhere, which is why a text narrower than this
        // broke one inside a word.
        let widest = widget.measure(
            Size {
                width: None,
                height: None,
            },
            Size {
                width: AvailableSpace::MinContent,
                height: AvailableSpace::MaxContent,
            },
            text,
        );
        let shown = widget
            .accessibility()
            .and_then(|access| access.name)
            .unwrap_or_default();
        let detail = if f64::from(tall.height) > own.height() + EPSILON {
            Some((
                Kind::ClippedText,
                format!(
                    "needs {:.0} high at its width, has {} ({shown:?})",
                    tall.height,
                    size(own)
                ),
            ))
        } else if f64::from(tight.width) > own.width() + EPSILON {
            Some((
                Kind::ClippedText,
                format!(
                    "needs {:.0} wide at the narrowest, has {} ({shown:?})",
                    tight.width,
                    size(own)
                ),
            ))
        } else if f64::from(widest.width) > own.width() + EPSILON
            && room.is_some_and(|room| room + EPSILON >= f64::from(widest.width))
        {
            Some((
                Kind::BrokenWord,
                format!(
                    "breaks {shown:?} inside a word: its widest word needs {:.0} wide and its \
                     line has {:.0}, in a row {:.0} wide",
                    widest.width,
                    own.width(),
                    room.unwrap_or_default()
                ),
            ))
        } else {
            None
        };
        if let Some((kind, detail)) = detail {
            out.push(Problem {
                kind,
                keys: keys.iter().rev().cloned().collect(),
                widget: widget.name().to_owned(),
                id: widget.test_id().map(str::to_owned),
                detail,
            });
        }
    }
}

/// A box that paints text but cannot hold it: the rows past the box are laid out and painted
/// nowhere, so a person sees one line cut short over space that stands empty.
fn cut_text(
    widget: &mut dyn Widget,
    keys: &[String],
    text: &mut tilo_ui_base::TextRenderer,
    out: &mut Vec<Problem>,
) {
    let Some(cut) = tilo_ui_base::widget::capability::capability_mut::<
        dyn tilo_ui_base::widget::TextFits,
    >(widget)
    .and_then(|fits| fits.cut_text(text)) else {
        return;
    };
    out.push(Problem {
        kind: Kind::ClippedText,
        keys: keys.iter().rev().cloned().collect(),
        widget: widget.name().to_owned(),
        id: widget.test_id().map(str::to_owned),
        detail: format!(
            "needs {:.0} high at its width, has {:.0}, so its last rows are never painted ({:?})",
            cut.needs, cut.has, cut.said
        ),
    });
}

/// A lift a list painted past the row it selects: it stands around what the row shows, grown by the
/// bleed a row grows its own face by ([`ui::widget::RowLift`]), so a lift reaching further fills
/// the gutters beside the row with the person's choice.
fn selection_lifts(widget: &dyn Widget, keys: &[String], out: &mut Vec<Problem>) {
    let Some(lifts) =
        tilo_ui_base::widget::capability::capability::<dyn ui::widget::PaintedRowLifts>(widget)
            .map(ui::widget::PaintedRowLifts::painted_row_lifts)
    else {
        return;
    };
    for lift in lifts {
        let Some(over) = reach_past(lift) else {
            continue;
        };
        out.push(Problem {
            kind: Kind::SelectionBleed,
            keys: keys.iter().rev().cloned().collect(),
            widget: widget.name().to_owned(),
            id: widget.test_id().map(str::to_owned),
            detail: format!(
                "selects {} of the {} its row shows, reaching {over:.0} past it",
                size(lift.rect),
                size(lift.content)
            ),
        });
    }
}

/// A chevron a list painted off the line of the row it folds: the box a tree's chevron takes holds
/// the step in front of its row's words, so the two share one centre
/// ([`ui::widget::virtual_list::RowChevron`]).
fn chevrons_on_their_lines(widget: &dyn Widget, keys: &[String], out: &mut Vec<Problem>) {
    let Some(chevrons) = tilo_ui_base::widget::capability::capability::<
        dyn ui::widget::virtual_list::PaintedRowChevrons,
    >(widget)
    .map(ui::widget::virtual_list::PaintedRowChevrons::painted_row_chevrons) else {
        return;
    };
    for chevron in chevrons {
        let Some(off) = chevron_off_line(chevron) else {
            continue;
        };
        out.push(Problem {
            kind: Kind::ChevronOffLine,
            keys: keys.iter().rev().cloned().collect(),
            widget: widget.name().to_owned(),
            id: widget.test_id().map(str::to_owned),
            detail: format!(
                "its chevron centres {off:.0} px off the line of the row it folds: {} against {}",
                chevron.rect.center().y,
                chevron.line.center().y
            ),
        });
    }
}

/// How far a chevron's centre stands from its row's line centre, past the half pixel a layout on
/// fractions of a pixel leaves.
pub(super) fn chevron_off_line(chevron: ui::widget::virtual_list::RowChevron) -> Option<f64> {
    if chevron.line.height() <= 0.0 {
        return None;
    }
    let off = (chevron.rect.center().y - chevron.line.center().y).abs();
    (off > 0.5).then_some(off)
}

/// A prompt a field painted wider than the line it prompts for: the text a person reads cut off
/// mid-word at whatever the field's clip falls on ([`ui::widget::PlaceholderFit`]).
fn prompt_fits(widget: &dyn Widget, keys: &[String], out: &mut Vec<Problem>) {
    let Some(fit) =
        tilo_ui_base::widget::capability::capability::<dyn ui::widget::PlaceholderFit>(widget)
            .and_then(ui::widget::PlaceholderFit::placeholder_fit)
    else {
        return;
    };
    if f64::from(fit.width) <= f64::from(fit.limit) + EPSILON {
        return;
    }
    out.push(Problem {
        kind: Kind::ClippedText,
        keys: keys.iter().rev().cloned().collect(),
        widget: widget.name().to_owned(),
        id: widget.test_id().map(str::to_owned),
        detail: format!(
            "prompts {:?} {:.0} wide, has {:.0}",
            fit.shown, fit.width, fit.limit
        ),
    });
}

/// How far a lift reaches past the row it selects, more than the bleed a row's face grows by.
pub(super) fn reach_past(lift: ui::widget::RowLift) -> Option<f64> {
    let room = Rect::new(
        lift.content.x0 - lift.bleed,
        lift.content.y0 - lift.bleed,
        lift.content.x1 + lift.bleed,
        lift.content.y1 + lift.bleed,
    );
    if lift.rect.width() <= 0.0 || lift.rect.height() <= 0.0 {
        return None;
    }
    [
        room.x0 - lift.rect.x0,
        lift.rect.x1 - room.x1,
        room.y0 - lift.rect.y0,
        lift.rect.y1 - room.y1,
    ]
    .into_iter()
    .fold(None, |most: Option<f64>, over| {
        (over > EPSILON)
            .then(|| most.map_or(over, |most| most.max(over)))
            .or(most)
    })
}
