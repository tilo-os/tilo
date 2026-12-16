//! Map the current spread to source passages in reading order.
use super::super::page::PageWindow;
use super::{Band, Laid, LaidBlock, LayoutKind, Reading, ReadingMode, Rect};
use tilo_ui_base::a11y::{AccessNode, Role};

pub(super) struct Fragment<'a> {
    block: &'a LaidBlock,
    start: usize,
    end: usize,
    pub(super) bounds: Rect,
}

impl<'a> Fragment<'a> {
    fn new(window: &PageWindow, block: &'a LaidBlock) -> Option<Self> {
        if let Some(bounds) = window.math_bounds(block) {
            return Some(Self {
                block,
                start: 0,
                end: block.char_len,
                bounds,
            });
        }
        let mut runs = window.runs(block);
        let (first, mut bounds) = runs.next()?;
        let mut start = first.char_start;
        let mut end = start + first.char_len;
        // Visual order may differ from source order for bidirectional text.
        for (run, rect) in runs {
            start = start.min(run.char_start);
            end = end.max(run.char_start + run.char_len);
            bounds = bounds.union(rect);
        }
        Some(Self {
            block,
            start,
            end,
            bounds,
        })
    }

    // A reflow can put a different passage in the same slot. A command
    // issued for the old passage must never annotate its replacement.
    fn key(&self, section: Option<i64>, text: &str) -> u64 {
        tilo_ui_base::a11y::hash_key(&(section, self.block.index, self.start, self.end, text))
    }

    fn text(&self) -> String {
        self.block
            .text
            .chars()
            .enumerate()
            .skip(self.start)
            .take(self.end - self.start)
            .map(|(i, c)| {
                if self.block.hard_breaks.binary_search(&i).is_ok() {
                    '\n'
                } else {
                    c
                }
            })
            .collect()
    }
}

impl Reading {
    // Decide from the sheet being drawn, including an outgoing page during
    // a swipe. Selection and assistive bounds use the same geometry.
    pub(super) fn paired(&self, laid: &Laid, start: usize) -> bool {
        self.mode == ReadingMode::TwoUp && start + 1 < laid.layout.page_count()
    }

    pub(super) fn columns(&self, laid: &Laid, start: usize) -> impl Iterator<Item = (usize, Rect)> {
        let content = self.text_rect(laid);
        let (first, second) = match self.mode {
            ReadingMode::TwoUp if !self.paired(laid, start) => {
                // On an odd final page keep the original line breaks and
                // reading position. Only move the column to the centre.
                let inset = (content.width() - f64::from(laid.measure)) / 2.0;
                ((start, content.inflate(-inset, 0.0)), None)
            }
            ReadingMode::TwoUp => {
                let x = content.center().x;
                (
                    (
                        start,
                        Rect {
                            x1: x - 24.0,
                            ..content
                        },
                    ),
                    Some((
                        start + 1,
                        Rect {
                            x0: x + 24.0,
                            ..content
                        },
                    )),
                )
            }
            ReadingMode::Continuous => {
                let viewport = Rect {
                    y0: self.rect.y0,
                    y1: self.rect.y1,
                    ..content
                };
                ((usize::MAX, viewport), None)
            }
            ReadingMode::Paged => ((start, content), None),
        };
        std::iter::once(first).chain(second)
    }

    pub(super) fn windows(&self, laid: &Laid) -> impl Iterator<Item = PageWindow> {
        self.columns(laid, self.first_page())
            .filter_map(move |(page, rect)| {
                PageWindow::new(&laid.layout, page, rect, self.viewport_offset(laid))
            })
    }

    pub(super) fn visible_blocks<'a>(&self, laid: &'a Laid) -> impl Iterator<Item = Fragment<'a>> {
        self.windows(laid).flat_map(move |window| {
            window
                .blocks(&laid.layout)
                .iter()
                .filter_map(move |block| Fragment::new(&window, block))
        })
    }

    pub(super) fn select_fragment(&mut self, key: u64) -> bool {
        if self.sample || self.selected.is_none() {
            return false;
        }
        let Some(laid) = &self.laid else {
            return false;
        };
        let Some(band) = self.visible_blocks(laid).find_map(|part| {
            (part.start < part.end && part.key(self.section, &part.text()) == key).then_some(Band {
                block: part.block.index,
                start: part.start,
                end: part.end,
            })
        }) else {
            return false;
        };
        self.stop_column();
        self.cancel_press();
        self.finish_selection([band]);
        true
    }

    pub(super) fn document(&self, laid: &Laid) -> AccessNode {
        let mut node = AccessNode::new(Role::Document);
        if !self.sample {
            if self.mode == ReadingMode::Continuous {
                if self.scroll_extent(laid) > 0.0 {
                    node = node
                        .with_description(format!("{:.0}%", (self.column_place() * 100.0).floor()));
                }
            } else if self.page_count() > 1 {
                node = node.with_description(format!("{} / {}", self.page + 1, self.page_count()));
            }
        }
        let mut name = String::new();
        let mut previous = None;
        for fragment in self.visible_blocks(laid) {
            let block = fragment.block;
            if let Some((index, end)) = previous {
                if index != block.index || block.hard_breaks.binary_search(&end).is_ok() {
                    name.push('\n');
                } else if end < fragment.start {
                    name.push(' ');
                }
            }
            previous = Some((block.index, fragment.end));
            // The one-line preview title can elide visually. Keep its full
            // name available to someone navigating by headings.
            let text = if self.is_location_sample()
                && block.kind == LayoutKind::Heading
                && let Some(title) = self.text.as_ref().and_then(|rich| rich.blocks.first())
            {
                title.text.clone()
            } else {
                fragment.text()
            };
            name.push_str(&text);
            let role = match block.kind {
                LayoutKind::Heading => Role::Heading { level: block.level },
                LayoutKind::Separator => Role::StaticText,
                _ => Role::Paragraph,
            };
            let mut child = AccessNode::new(role).with_bounds(fragment.bounds);
            if !self.sample && !self.selected.is_none() && fragment.start < fragment.end {
                child = child.with_key(fragment.key(self.section, &text));
                child.state.context_menu = true;
            }
            node.children.push(child.with_name(text));
        }
        node.with_name(name).with_keyed_action_routes(&self.key)
    }
}
