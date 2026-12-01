//! Find in a document: the [`Findable`] capability and the helpers a window's find uses.

use vello::Scene;
use vello::kurbo::{Affine, Rect, RoundedRect, Stroke};
use vello::peniko::Fill;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::widget::capability::capability_mut;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum FindMode {
    #[default]
    Text,
    Hex,
    Regex,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(default)]
pub struct FindOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub mode: FindMode,
}

impl FindOptions {
    /// Whether it runs as the find runs when nobody chose otherwise: any case, whole words as
    /// part of words, matching text.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// These options with `option` chosen: the key the find's options menu names a choice by
    /// (`case`, `whole`, `regex`, `text`, `hex`). A choice this find offers nothing for leaves
    /// them as they are.
    #[must_use]
    pub fn choosing(mut self, option: &str, abilities: FindAbilities) -> Self {
        match option {
            "case" => self.match_case = !self.match_case,
            "whole" => self.whole_word = !self.whole_word,
            "regex" if abilities.regex => {
                self.mode = if self.mode == FindMode::Regex {
                    FindMode::Text
                } else {
                    FindMode::Regex
                };
            }
            "text" if abilities.hex => self.mode = FindMode::Text,
            "hex" if abilities.hex => self.mode = FindMode::Hex,
            _ => {}
        }
        self
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(default)]
pub struct FindAbilities {
    pub replace: bool,
    pub regex: bool,
    pub hex: bool,
}

impl FindAbilities {
    /// What `target` offers.
    #[must_use]
    pub fn of(target: &dyn Findable) -> Self {
        Self {
            replace: target.supports_replace(),
            regex: target.supports_regex(),
            hex: target.supports_hex(),
        }
    }

    /// What the first [`Findable`] in `root`'s subtree offers; nothing beyond matching when
    /// there is none.
    #[must_use]
    pub fn of_root(root: &mut dyn Widget) -> Self {
        with_findable(root, &mut |target| Self::of(target)).unwrap_or_default()
    }

    /// Whether it offers nothing beyond matching text.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// `options` as this find can run them: a mode it does not offer falls back to text.
    #[must_use]
    pub fn allow(self, mut options: FindOptions) -> FindOptions {
        let offered = match options.mode {
            FindMode::Text => true,
            FindMode::Hex => self.hex,
            FindMode::Regex => self.regex,
        };
        if !offered {
            options.mode = FindMode::Text;
        }
        options
    }
}

/// One match, as a span of the findable's own content (a byte range of its text, or of its
/// bytes in hex mode).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FindMatch {
    pub start: usize,
    pub end: usize,
}

impl FindMatch {
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// A find a view ran on its own rather than through the window's search: an action went to
/// a match of `query` (an agent's "go to result").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnFind {
    pub query: String,
    pub options: FindOptions,
    pub current: usize,
}

/// A view whose content can be searched in place.
pub trait Findable {
    fn find(&mut self, query: &str, options: FindOptions) -> Vec<FindMatch>;

    fn reveal(&mut self, index: usize);

    fn mark_current(&mut self, _index: usize) {}

    fn set_find_cover(&mut self, _cover: Option<Rect>) {}

    fn clear_find(&mut self) {
        let _ = self.find("", FindOptions::default());
    }

    fn supports_replace(&self) -> bool {
        false
    }

    fn replace(&mut self, _index: usize, _with: &str) -> bool {
        false
    }

    fn replace_all(&mut self, _with: &str) -> usize {
        0
    }

    fn replaces_later(&self) -> bool {
        false
    }

    fn supports_hex(&self) -> bool {
        false
    }

    fn supports_regex(&self) -> bool {
        false
    }

    fn step(&mut self, _forward: bool) -> bool {
        false
    }

    /// A number that changes whenever the content under the find changes (an
    /// edit, a page's text arriving). A host finds again on its next pass when
    /// it moved, keeping the current match, so the counter never lags the
    /// content. The default never changes; such a view refreshes itself.
    fn content_revision(&self) -> u64 {
        0
    }

    fn take_engine_results(&mut self) -> Option<(usize, Option<usize>)> {
        None
    }

    fn take_own_find(&mut self) -> Option<OwnFind> {
        None
    }
}

const CURRENT_MATCH_OUTLINE: f64 = 1.5;

/// Paint one match highlight over `rect`, the span of the matched glyphs —
/// never a whole line or block. Every match is a wash of the searcher's own
/// selection colour; the current one is stronger and outlined so it can be
/// told apart at a glance.
pub fn paint_find_match(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    current: bool,
    theme: &Theme,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let intent = &theme.tokens.colors.intent;
    let radius = f64::from(theme.tokens.radii.detail) / 2.0;
    let shape = RoundedRect::from_rect(rect, radius);
    if current {
        use crate::color_compat::ColorCompat;
        let strong = intent.selection_tint.with_alpha_factor(2.0);
        scene.fill(Fill::NonZero, transform, strong, None, &shape);
        // The outline lies inside the span, so it never reaches past it.
        let half = CURRENT_MATCH_OUTLINE / 2.0;
        if rect.width() > CURRENT_MATCH_OUTLINE && rect.height() > CURRENT_MATCH_OUTLINE {
            let outline =
                RoundedRect::from_rect(rect.inflate(-half, -half), (radius - half).max(0.0));
            scene.stroke(
                &Stroke::new(CURRENT_MATCH_OUTLINE),
                transform,
                intent.accent_ink,
                None,
                &outline,
            );
        }
    } else {
        scene.fill(
            Fill::NonZero,
            transform,
            intent.selection_tint,
            None,
            &shape,
        );
    }
}

/// What a find over one [`Findable`] has found: how many matches, which is current, and the
/// query and content they were found for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindSession {
    matches: usize,
    current: Option<usize>,
    searched: Option<(String, FindOptions)>,
    searched_revision: u64,
    engine_results: bool,
    reveal_after_edit: bool,
}

impl FindSession {
    /// How many matches the last find found.
    #[must_use]
    pub fn matches(&self) -> usize {
        self.matches
    }

    /// `(current, total)` — the counter's numbers, 1-based current.
    #[must_use]
    pub fn position(&self) -> Option<(usize, usize)> {
        self.current
            .map(|current| (current.saturating_add(1), self.matches))
    }

    /// The results of a view whose engine finds on its own: `total` matches, `current` the
    /// 0-based one shown.
    pub fn set_results(&mut self, total: usize, current: Option<usize>) {
        self.engine_results = true;
        self.matches = total;
        self.current = current.filter(|&c| c < total);
    }

    /// Whether `query` under `options` is not what the matches were found for.
    #[must_use]
    pub fn is_stale(&self, query: &str, options: FindOptions) -> bool {
        self.searched
            .as_ref()
            .is_none_or(|(searched, with)| searched != query || *with != options)
    }

    /// Whether the content under the find changed since it last ran.
    #[must_use]
    pub fn content_moved(&self, target: &dyn Findable) -> bool {
        self.searched.is_some() && self.searched_revision != target.content_revision()
    }

    /// Find `query` again and show the match nearest `keep` (the first
    /// with `None`): the query or an option changed.
    pub fn search(
        &mut self,
        target: &mut dyn Findable,
        query: &str,
        options: FindOptions,
        keep: Option<usize>,
    ) {
        self.reveal_after_edit = false;
        if self.find(target, query, options, keep)
            && let Some(current) = self.current
        {
            target.reveal(current);
        }
    }

    /// Find `query` again without moving the view, keeping the current
    /// match: the content changed under the find. After a replacement the
    /// view applied later, the match now current is shown as after any
    /// replacement.
    pub fn refresh(&mut self, target: &mut dyn Findable, query: &str, options: FindOptions) {
        let keep = self.current;
        if self.reveal_after_edit {
            self.search(target, query, options, keep);
            return;
        }
        if self.find(target, query, options, keep)
            && let Some(current) = self.current
        {
            target.mark_current(current);
        }
    }

    /// Replace the current match of `query` under `options` with `with`, or
    /// every match (`all`), then show the match that is current after it:
    /// the one that followed the replaced match. A view that applies the
    /// edit later is found again once its content moved. Returns whether the
    /// view took the replacement.
    pub fn replace(
        &mut self,
        target: &mut dyn Findable,
        query: &str,
        options: FindOptions,
        with: &str,
        all: bool,
    ) -> bool {
        let current = self.current;
        let changed = if all {
            target.replace_all(with) > 0
        } else {
            current.is_some_and(|current| target.replace(current, with))
        };
        if changed && target.replaces_later() {
            self.reveal_after_edit = true;
        } else {
            self.search(target, query, options, current);
        }
        changed
    }

    fn find(
        &mut self,
        target: &mut dyn Findable,
        query: &str,
        options: FindOptions,
        keep: Option<usize>,
    ) -> bool {
        let found = target.find(query, options);
        self.searched = Some((query.to_owned(), options));
        self.searched_revision = target.content_revision();
        if self.engine_results && found.is_empty() && !query.is_empty() {
            return false;
        }
        self.matches = found.len();
        self.current =
            (self.matches > 0).then(|| keep.unwrap_or(0).min(self.matches.saturating_sub(1)));
        true
    }

    /// Show the current match again (what covers the view changed); whether there was one
    /// to show.
    pub fn reveal_current(&self, target: &mut dyn Findable) -> bool {
        if let Some(current) = self.current {
            target.reveal(current);
        }
        self.current.is_some()
    }

    /// Make the next (or previous) match current, wrapping, and show it.
    pub fn step(&mut self, target: &mut dyn Findable, forward: bool) {
        if target.step(forward) {
            return;
        }
        if self.matches == 0 {
            return;
        }
        let current = self.current.unwrap_or(0);
        let next = if forward {
            current
                .saturating_add(1)
                .checked_rem(self.matches)
                .unwrap_or(0)
        } else {
            current
                .checked_sub(1)
                .unwrap_or_else(|| self.matches.saturating_sub(1))
        };
        self.current = Some(next);
        target.reveal(next);
    }

    /// The find ended: the view stops painting matches.
    pub fn clear(&mut self, target: &mut dyn Findable) {
        target.clear_find();
        self.matches = 0;
        self.current = None;
        self.searched = None;
    }

    /// Forget the matches without telling a view (it is gone).
    pub fn forget(&mut self) {
        self.matches = 0;
        self.current = None;
        self.searched = None;
    }
}

/// Run `visit` on the first [`Findable`] in `widget`'s subtree; `None`
/// when there is none.
pub fn with_findable<R>(
    widget: &mut dyn Widget,
    visit: &mut dyn FnMut(&mut dyn Findable) -> R,
) -> Option<R> {
    if let Some(target) = capability_mut::<dyn Findable>(&mut *widget) {
        return Some(visit(target));
    }
    for child in widget.children_mut() {
        if let Some(result) = with_findable(child, visit) {
            return Some(result);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_match_highlight_paints_exactly_the_matched_span() {
        let theme = Theme::dark();
        let (w, h) = (64_u32, 32_u32);
        let span = Rect::new(10.0, 8.0, 40.0, 24.0);
        for current in [false, true] {
            let mut scene = Scene::new();
            paint_find_match(&mut scene, Affine::IDENTITY, span, current, &theme);
            let mut pixels = vec![0_u8; (w * h * 4) as usize];
            {
                let mut target = tilo_cpu_raster::Target::new(&mut pixels, w, h, w as usize * 4)
                    .expect("a target");
                tilo_cpu_raster::CpuRasterizer::default().render(
                    scene.encoding(),
                    &mut target,
                    None,
                    tilo_cpu_raster::color::AlphaColor::from_rgba8(0, 0, 0, 255),
                );
            }
            let painted = |x: u32, y: u32| {
                let at = ((y * w + x) * 4) as usize;
                pixels[at..at + 3].iter().any(|channel| *channel != 0)
            };
            assert!(painted(25, 16), "the span is painted (current: {current})");
            for y in 0..h {
                for x in [9, 40] {
                    assert!(
                        !painted(x, y),
                        "nothing is painted beside the span at ({x}, {y}) (current: {current})"
                    );
                }
            }
            for x in 0..w {
                for y in [7, 24] {
                    assert!(
                        !painted(x, y),
                        "nothing is painted above or below the span at ({x}, {y}) (current: {current})"
                    );
                }
            }
        }
    }
}
