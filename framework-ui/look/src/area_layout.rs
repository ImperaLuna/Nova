use crate::document::Document;
use crate::paragraphs::{index_at, shown, shown_at};
use gpui::{Font, Hsla, Pixels, Point, SharedString, TextRun, Window, WrappedLine, point, px};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Top {
    pub paragraph: usize,
    pub offset: Pixels,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Metrics {
    pub font: Font,
    pub color: Hsla,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub width: Pixels,
    pub height: Pixels,
}

pub(crate) struct Shaped {
    pub line: WrappedLine,
    pub range: Range<usize>,
    text: String,
    rows: Vec<usize>,
    line_height: Pixels,
    continues: bool,
}

impl Shaped {
    pub fn height(&self) -> Pixels {
        self.line_height * self.rows.len() as f32
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn row_of(&self, shown: usize) -> usize {
        self.rows.partition_point(|start| *start <= shown).saturating_sub(1)
    }

    fn x_in(&self, row: usize, shown: usize) -> Pixels {
        if self.rows.get(row) == Some(&shown) {
            return px(0.0);
        }
        self.line.position_for_index(shown, self.line_height).map_or(px(0.0), |at| at.x)
    }

    pub fn caret(&self, index: usize) -> Point<Pixels> {
        let shown = shown_at(&self.text, index.saturating_sub(self.range.start).min(self.text.len()));
        let row = self.row_of(shown);
        point(self.x_in(row, shown), self.line_height * row as f32)
    }

    pub fn row_at(&self, y: Pixels) -> usize {
        ((y / self.line_height).floor().max(0.0) as usize).min(self.row_count() - 1)
    }

    pub fn row_start(&self, row: usize) -> usize {
        self.range.start + index_at(&self.text, self.rows[row])
    }

    pub fn row_end(&self, row: usize) -> usize {
        let end = match self.rows.get(row + 1) {
            Some(next) => index_at(&self.text, *next),
            None if self.continues => self.text.len(),
            None => return self.range.end,
        };
        let last = self.text[..end].grapheme_indices(true).next_back().map_or(0, |(at, _)| at);
        (self.range.start + last).max(self.row_start(row))
    }

    pub fn index_in(&self, row: usize, x: Pixels) -> usize {
        let middle = self.line_height * (row as f32 + 0.5);
        let (Ok(shown) | Err(shown)) =
            self.line.closest_index_for_position(point(x.max(px(0.0)), middle), self.line_height);
        let index = self.range.start + index_at(&self.text, shown);
        index.clamp(self.row_start(row), self.row_end(row).max(self.row_start(row)))
    }

    pub fn spans(&self, selected: &Range<usize>) -> Vec<(usize, Pixels, Pixels)> {
        let within =
            |index: usize| shown_at(&self.text, index.clamp(self.range.start, self.range.end) - self.range.start);
        if selected.is_empty() || selected.start > self.range.end || selected.end < self.range.start {
            return Vec::new();
        }
        let (start, end) = (within(selected.start), within(selected.end));
        (0..self.row_count())
            .filter_map(|row| {
                let row_end = self.rows.get(row + 1).copied().unwrap_or(self.line.len());
                let (from, to) = (start.max(self.rows[row]), end.min(row_end));
                (from < to).then(|| (row, self.x_in(row, from), self.x_in(row, to)))
            })
            .collect()
    }
}

pub(crate) struct Lines<'a> {
    pub document: &'a Document,
    pub metrics: &'a Metrics,
    pub window: &'a Window,
}

impl Lines<'_> {
    pub fn last(&self) -> usize {
        self.document.paragraphs.last()
    }

    pub fn shape(&self, paragraph: usize) -> Option<Shaped> {
        let range = self.document.paragraphs.range(paragraph);
        let text = self.document.text()[range.clone()].to_owned();
        let continues = self.document.paragraphs.continues(paragraph);
        self.shape_text(text, range, continues)
    }

    pub fn shape_text(&self, text: String, range: Range<usize>, continues: bool) -> Option<Shaped> {
        let Metrics { font, color, font_size, line_height, width, .. } = self.metrics;
        let drawn = shown(&text).into_owned();
        let run = TextRun {
            len: drawn.len(),
            font: font.clone(),
            color: *color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            self.window.text_system().shape_text(SharedString::from(drawn), *font_size, &[run], Some(*width), None);
        let line = match shaped {
            Ok(lines) => lines.into_iter().next()?,
            Err(error) => {
                eprintln!("WARN nova-ui: can't lay out text: {error}");
                return None;
            }
        };
        let breaks = line
            .wrap_boundaries()
            .iter()
            .filter_map(|boundary| Some(line.runs().get(boundary.run_ix)?.glyphs.get(boundary.glyph_ix)?.index));
        let rows = std::iter::once(0).chain(breaks).collect();
        Some(Shaped { line, range, text, rows, line_height: *line_height, continues })
    }

    fn height(&self, paragraph: usize) -> Pixels {
        self.shape(paragraph).map_or(self.metrics.line_height, |shaped| shaped.height())
    }

    pub fn holding(&self, index: usize) -> Option<(usize, Shaped)> {
        let paragraph = self.document.paragraphs.holding(index);
        self.shape(paragraph).map(|shaped| (paragraph, shaped))
    }

    fn back(&self, mut top: Top) -> Top {
        while top.offset < px(0.0) {
            if top.paragraph == 0 {
                top.offset = px(0.0);
                break;
            }
            top.paragraph -= 1;
            top.offset += self.height(top.paragraph);
        }
        top
    }

    pub fn settle(&self, top: Top) -> Top {
        let mut top = self.back(Top { paragraph: top.paragraph.min(self.last()), ..top });
        while top.paragraph < self.last() {
            let height = self.height(top.paragraph);
            if top.offset < height {
                break;
            }
            top.offset -= height;
            top.paragraph += 1;
        }
        let mut below = -top.offset;
        for paragraph in top.paragraph..=self.last() {
            below += self.height(paragraph);
            if below >= self.metrics.height {
                return top;
            }
        }
        self.back(Top { offset: top.offset - (self.metrics.height - below), ..top })
    }

    pub fn reveal(&self, top: Top, cursor: usize) -> Top {
        let Some((paragraph, shaped)) = self.holding(cursor) else { return top };
        let y = shaped.caret(cursor).y;
        if paragraph < top.paragraph || (paragraph == top.paragraph && y < top.offset) {
            return Top { paragraph, offset: y };
        }
        let bottom = y + self.metrics.line_height;
        let mut down = bottom - top.offset;
        for above in top.paragraph..paragraph {
            if down > self.metrics.height {
                break;
            }
            down += self.height(above);
        }
        if down <= self.metrics.height {
            return top;
        }
        self.back(Top { paragraph, offset: bottom - self.metrics.height })
    }

    pub fn index_at(&self, top: Top, at: Point<Pixels>) -> usize {
        let mut paragraph = top.paragraph.min(self.last());
        let mut y = at.y + top.offset;
        while y < px(0.0) && paragraph > 0 {
            paragraph -= 1;
            y += self.height(paragraph);
        }
        while paragraph < self.last() {
            let height = self.height(paragraph);
            if y < height {
                break;
            }
            y -= height;
            paragraph += 1;
        }
        let Some(shaped) = self.shape(paragraph) else { return 0 };
        shaped.index_in(shaped.row_at(y), at.x)
    }

    pub fn vertical(&self, cursor: usize, rows: isize, x: Pixels) -> usize {
        let Some((mut paragraph, mut shaped)) = self.holding(cursor) else { return cursor };
        let mut row = shaped.row_at(shaped.caret(cursor).y + self.metrics.line_height / 2.0);
        let mut left = rows.unsigned_abs();
        let down = rows > 0;
        while left > 0 {
            let room = if down { shaped.row_count() - 1 - row } else { row };
            let step = left.min(room);
            row = if down { row + step } else { row - step };
            left -= step;
            if left == 0 {
                break;
            }
            let beyond = if down { paragraph == self.last() } else { paragraph == 0 };
            if beyond {
                return if down { self.document.text().len() } else { 0 };
            }
            paragraph = if down { paragraph + 1 } else { paragraph - 1 };
            let Some(next) = self.shape(paragraph) else { return cursor };
            shaped = next;
            row = if down { 0 } else { shaped.row_count() - 1 };
            left -= 1;
        }
        shaped.index_in(row, x)
    }
}
