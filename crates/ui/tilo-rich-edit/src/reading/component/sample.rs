//! A location preview is one sheet. Keep the chapter heading still while the
//! reader scrubs through excerpts, including the last few words of a chapter.
use super::{
    Affine, ChapterLayout, FontChoice, LaidBlock, LayoutKind, Pose, Reading, TextRenderer,
};
use tilo_ui_base::motion::{Follow, frame_now};
use tilo_ui_base::text_render::{TextStyle, TextWeight};
use tilo_ui_base::tokens::{EffectiveMotion, MotionSource};

/// Use the same composed lines as the book, but give the heading one line
/// and the excerpt all the complete lines left below it. A book's paragraph
/// spacing and widow/orphan rules would send those words to a hidden page.
pub(super) fn fit(
    layout: &mut ChapterLayout,
    width: f32,
    height: f32,
    face: &FontChoice,
    text: &mut TextRenderer,
) {
    let mut top = 0.0;
    for block in &mut layout.blocks {
        let heading = block.kind == LayoutKind::Heading;
        if top > 0.0 {
            top += block.line_height * 0.35;
        }
        let mut bottom = top;
        let mut keep = 0;
        for line in &mut block.lines {
            if (heading && keep > 0) || bottom + block.line_height > height {
                break;
            }
            line.y = bottom;
            bottom += block.line_height;
            keep += 1;
        }
        if keep < block.lines.len() {
            block.lines.truncate(keep);
            elide_last_line(block, width, face, text);
        }
        block.top = top;
        block.bottom = bottom;
        top = bottom;
    }
    layout.total_height = top;
    layout.pages = vec![0.0];
}

/// Samples contain plain text in a single style. Shape the last line as a
/// whole so the ellipsis stays on the correct side of bidirectional text.
fn elide_last_line(block: &mut LaidBlock, width: f32, face: &FontChoice, text: &mut TextRenderer) {
    let Some(line) = block.lines.last_mut() else {
        return;
    };
    let Some(start) = line.runs.iter().map(|run| run.char_start).min() else {
        return;
    };
    let Some(run) = line.runs.first_mut() else {
        return;
    };
    let weight = if run.bold {
        TextWeight::Bold
    } else {
        TextWeight::Regular
    };
    let style = TextStyle::new(block.size)
        .with_family(face.clone())
        .with_weight(weight);
    let tail: String = block.text.chars().skip(start).collect();
    let shown = text.elide_to_width_style(&tail, width, &style);
    run.width = text.measure_style(&shown, None, &style).0;
    run.x = if line.rtl { width - run.width } else { 0.0 };
    run.rtl = line.rtl;
    run.char_start = start;
    run.char_len = shown.chars().count();
    run.text.clone_from(&shown);
    run.display_text.clone_from(&shown);
    line.runs.truncate(1);
    line.glyph_scale = 1.0;
    block.text = block
        .text
        .chars()
        .take(start)
        .chain(shown.chars())
        .collect();
    block.char_len = block.text.chars().count();
}

impl Reading {
    pub(super) fn is_location_sample(&self) -> bool {
        self.sample && !self.boundary.is_none() && !self.flush
    }

    pub(super) fn settle_excerpt(&mut self, motion: EffectiveMotion) {
        let now = frame_now();
        if motion.reduced() || !self.animate_turns || self.turn.is_some() {
            self.excerpt.snap(true);
        } else {
            self.excerpt
                .show(true, Follow::READING, motion, MotionSource::Gesture, now);
        }
    }

    pub(super) fn excerpt_pose(&self) -> Pose {
        let remaining = 1.0 - self.excerpt.progress(frame_now());
        Pose {
            transform: Affine::translate((0.0, -3.0 * remaining)),
            opacity: 1.0 - 0.35 * tilo_ui_base::num::f32_of_f64(remaining),
        }
    }
}
