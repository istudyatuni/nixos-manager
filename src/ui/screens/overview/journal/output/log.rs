use std::{collections::VecDeque, num::NonZeroUsize, ops::Range};

use iced::{
    Font, Pixels, Point, Rectangle, Renderer, Size,
    advanced::{
        graphics::text::{
            Paragraph,
            cosmic_text::{Affinity, Cursor},
        },
        renderer::{self, Renderer as _},
        text::{self, Paragraph as _, Renderer as _},
    },
    alignment,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    command_runner::{COMMAND_PROMPT, LogLine},
    session_log::CommandFailure,
    ui::style::{colors, spacing},
};

use super::search::Search;

const FONT_SIZE: Pixels = Pixels(13.0);
// Iced rounds scroll offsets to whole pixels, so trimming rows must shift the text by whole pixels too
const LINE_HEIGHT: Pixels = Pixels(17.0);
const FAILURE_MARKER_WIDTH: f32 = 3.0;

#[derive(Default)]
pub(super) struct Log {
    lines: VecDeque<Line>,
    first: usize,
    laid_out: usize,
    width: f32,
    bottom: f64,
    pub(super) search: Option<Search>,
    selection: Option<(Position, Position)>,
    draw_origin: Option<Point>,
    drawn_lines: Vec<usize>,
}

struct Line {
    text: String,
    is_command: bool,
    failure: Option<CommandFailure>,
    drawn: bool,
    paragraph: Option<Paragraph>,
    top: f64,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Position {
    line: usize,
    byte: usize,
}

pub(super) enum Select {
    Start,
    Extend,
    Word,
}

impl Log {
    pub(super) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub(super) fn text(&self) -> Option<String> {
        (!self.is_empty()).then(|| {
            self.lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    pub(super) fn append(&mut self, lines: impl IntoIterator<Item = LogLine>, limit: NonZeroUsize) {
        let old_len = self.lines.len();
        self.lines.extend(lines.into_iter().map(|line| Line {
            text: line.text,
            is_command: line.is_command,
            failure: line.failure,
            drawn: false,
            paragraph: None,
            top: 0.0,
        }));
        let excess = self.retain_last(limit);
        if let Some(search) = &mut self.search {
            let start = old_len.saturating_sub(excess);
            for (index, line) in self.lines.range(start..).enumerate() {
                search.scan(self.first + start + index, &line.text);
            }
        }
    }

    pub(super) fn retain_last(&mut self, limit: NonZeroUsize) -> usize {
        let excess = self.lines.len().saturating_sub(limit.get());
        if excess == 0 {
            return 0;
        }
        self.lines.drain(..excess);
        self.first += excess;
        if let Some(search) = &mut self.search {
            search.discard_before(self.first);
        }
        self.laid_out = self.laid_out.saturating_sub(excess);
        self.invalidate_drawn();
        if let Some((anchor, end)) = &mut self.selection {
            let first = Position {
                line: self.first,
                byte: 0,
            };
            *anchor = (*anchor).max(first);
            *end = (*end).max(first);
        }
        excess
    }

    pub(super) fn layout(&mut self, width: f32) -> f32 {
        if self.width != width {
            self.width = width;
            self.bottom = 0.0;
            self.laid_out = 0;
        }
        let bounds = Size::new(width, f32::INFINITY);
        for line in self.lines.range_mut(self.laid_out..) {
            let paragraph = match &mut line.paragraph {
                Some(paragraph) => {
                    paragraph.resize(bounds);
                    paragraph
                }
                None => {
                    let paragraph = if line.is_command
                        && let Some(command) = line.text.strip_prefix(COMMAND_PROMPT)
                    {
                        let spans: [text::Span<'_>; 2] = [
                            text::Span::new(COMMAND_PROMPT),
                            text::Span::new(command).color(colors::TEXT_MUTED),
                        ];
                        Paragraph::with_spans(log_text(spans.as_slice(), bounds))
                    } else {
                        Paragraph::with_text(log_text(line.text.as_str(), bounds))
                    };
                    line.paragraph.insert(paragraph)
                }
            };
            line.top = self.bottom;
            self.bottom += f64::from(paragraph.min_height().max(LINE_HEIGHT.0));
        }
        self.laid_out = self.lines.len();
        (self.bottom - self.top()) as f32
    }

    pub(super) fn set_query(&mut self, query: String) {
        let mut search = Search::new(query);
        for (index, line) in self.lines.iter().enumerate() {
            search.scan(self.first + index, &line.text);
        }
        self.search = Some(search);
    }

    /// Called after layout so wrapped matches use their actual visual row.
    pub(super) fn take_search_target(&mut self) -> Option<f32> {
        let search = self.search.as_mut()?;
        if !std::mem::take(&mut search.reveal) {
            return None;
        }
        let found = search.selected()?;
        let line = &self.lines[found.line - self.first];
        let paragraph = line.paragraph.as_ref()?;
        let run = paragraph.buffer().layout_runs().find(|run| {
            run.glyphs
                .iter()
                .any(|g| (g.start..g.end).contains(&found.bytes.start))
        });
        let center = run.map_or(LINE_HEIGHT.0 / 2.0, |run| {
            run.line_top + run.line_height / 2.0
        });
        Some((line.top - self.top()) as f32 + spacing::MD + center)
    }

    pub(super) fn select_all(&mut self) {
        if let Some(last) = self.lines.back() {
            self.selection = Some((
                Position {
                    line: self.first,
                    byte: 0,
                },
                Position {
                    line: self.first + self.lines.len() - 1,
                    byte: last.text.len(),
                },
            ));
        }
    }

    pub(super) fn select_at(
        &mut self,
        bounds: Rectangle,
        viewport: Rectangle,
        point: Point,
        select: Select,
    ) {
        let Some(visible) = bounds.intersection(&viewport) else {
            return;
        };
        let y = point.y.clamp(visible.y, visible.y + visible.height) - bounds.y;
        let index = self.line_at(y);
        let Some(line) = self.lines.get(index) else {
            return;
        };
        let paragraph = line.paragraph.as_ref().expect("laid-out log");
        let local_y = y - (line.top - self.top()) as f32;
        let cursor = paragraph
            .buffer()
            .hit((point.x - bounds.x).max(0.0), local_y);
        let byte = cursor.map_or(line.text.len(), |cursor| cursor.index);
        let end = Position {
            line: self.first + index,
            byte: line.text.floor_char_boundary(byte),
        };
        self.selection = Some(match select {
            Select::Start => (end, end),
            Select::Extend => (self.selection.map_or(end, |(anchor, _)| anchor), end),
            Select::Word => {
                // a cursor after the glyph belongs to the word before that boundary
                let byte = if cursor.is_some_and(|cursor| cursor.affinity == Affinity::Before) {
                    end.byte.saturating_sub(1)
                } else {
                    end.byte
                };
                if let Some((start, word)) = line
                    .text
                    .unicode_word_indices()
                    .find(|&(start, word)| (start..start + word.len()).contains(&byte))
                {
                    (
                        Position { byte: start, ..end },
                        Position {
                            byte: start + word.len(),
                            ..end
                        },
                    )
                } else {
                    (end, end)
                }
            }
        });
    }

    pub(super) fn copy_selection(&self) -> Option<String> {
        let Range { start, end } = self.selection()?;
        let mut output = String::new();
        for index in start.line..=end.line {
            let line = &self.lines[index - self.first].text;
            let from = if index == start.line { start.byte } else { 0 };
            let to = if index == end.line {
                end.byte
            } else {
                line.len()
            };
            if index != start.line {
                output.push('\n');
            }
            output.push_str(&line[from..to]);
        }
        Some(output)
    }

    pub(super) fn draw(
        &mut self,
        renderer: &mut Renderer,
        bounds: Rectangle,
        viewport: Rectangle,
        focused: bool,
    ) {
        let Some(visible) = bounds.intersection(&viewport) else {
            return;
        };
        let origin = bounds.position();
        if self.draw_origin.replace(origin) != Some(origin) {
            self.invalidate_drawn();
        }
        let start = self.line_at(visible.y - bounds.y);
        let bottom = visible.y + visible.height;
        let top = self.top();
        let selection = if focused { self.selection() } else { None };

        let search = self
            .search
            .as_ref()
            .filter(|search| search.selected().is_some());
        for (index, line) in self.lines.range_mut(start..).enumerate() {
            let y = bounds.y + (line.top - top) as f32;
            if y >= bottom {
                break;
            }
            let id = self.first + start + index;
            let paragraph = line.paragraph.as_ref().expect("laid-out log");
            let position = Point::new(bounds.x, y);
            if line.failure.as_ref().is_some_and(CommandFailure::is_failed)
                && let Some(bounds) = viewport.intersection(&Rectangle {
                    x: bounds.x - spacing::MD,
                    y,
                    width: FAILURE_MARKER_WIDTH,
                    height: paragraph.min_height().max(LINE_HEIGHT.0),
                })
            {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        ..renderer::Quad::default()
                    },
                    colors::DANGER,
                );
            }
            let selected_bytes = selection
                .as_ref()
                .filter(|range| (range.start.line..=range.end.line).contains(&id))
                .map(|range| {
                    let from = if id == range.start.line {
                        range.start.byte
                    } else {
                        0
                    };
                    let to = if id == range.end.line {
                        range.end.byte
                    } else {
                        line.text.len()
                    };
                    from..to
                });
            if search.is_some() || selected_bytes.is_some() {
                draw_highlights(
                    renderer,
                    paragraph,
                    position,
                    visible,
                    id,
                    search,
                    selected_bytes,
                );
            }
            if !line.text.is_empty() {
                // Draw the same shaped text that layout and selection use.
                let size = Size::new(bounds.width, paragraph.min_height());
                let clip_bounds = Rectangle::new(position, size);
                renderer.fill_paragraph(paragraph, position, colors::TEXT, clip_bounds);
                if !line.drawn {
                    self.drawn_lines.push(id);
                    line.drawn = true;
                }
            }
        }
    }

    fn invalidate_drawn(&mut self) {
        // Iced compares paragraph metrics when diffing frames. Moving the
        // rows can put different text at the same position with equal metrics.
        // Expire references in the renderer's frame history for drawn rows.
        let bounds = Size::new(self.width, f32::INFINITY);
        for id in self.drawn_lines.drain(..) {
            if let Some(index) = id.checked_sub(self.first) {
                let line = &mut self.lines[index];
                line.paragraph.as_mut().expect("drawn log").resize(bounds);
                line.drawn = false;
            }
        }
    }

    fn selection(&self) -> Option<Range<Position>> {
        let (anchor, end) = self.selection?;
        (anchor != end).then(|| anchor.min(end)..anchor.max(end))
    }

    pub(super) fn top(&self) -> f64 {
        self.lines.front().map_or(self.bottom, |line| line.top)
    }

    fn line_at(&self, y: f32) -> usize {
        let y = self.top() + f64::from(y);
        self.lines
            .partition_point(|line| line.top <= y)
            .saturating_sub(1)
    }
}

fn draw_highlights(
    renderer: &mut Renderer,
    paragraph: &Paragraph,
    position: Point,
    visible: Rectangle,
    line: usize,
    search: Option<&Search>,
    selection: Option<Range<usize>>,
) {
    for run in paragraph.buffer().layout_runs() {
        let y = position.y + run.line_top;
        if y >= visible.y + visible.height {
            break;
        }
        if y + run.line_height <= visible.y {
            continue;
        }
        let mut highlight = |bytes: &Range<usize>, color| {
            let from = Cursor::new(0, bytes.start);
            let to = Cursor::new(0, bytes.end);
            if let Some((x, width)) = run.highlight(from, to)
                && let Some(bounds) = visible.intersection(&Rectangle {
                    x: position.x + x,
                    y,
                    width,
                    height: run.line_height,
                })
            {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        ..renderer::Quad::default()
                    },
                    color,
                );
            }
        };
        if let Some(search) = search {
            // Bidirectional text can put the glyphs in a different order than their bytes.
            let (start, end) = run
                .glyphs
                .iter()
                .fold((usize::MAX, 0), |(start, end), glyph| {
                    (start.min(glyph.start), end.max(glyph.end))
                });
            for (found, current) in search.matches_in(line, start..end) {
                let color = if current {
                    colors::HIGHLIGHT
                } else {
                    colors::BORDER_MUTED
                };
                highlight(&found.bytes, color);
            }
        }
        if let Some(bytes) = &selection {
            highlight(bytes, colors::BORDER);
        }
    }
}

fn log_text<T>(content: T, bounds: Size) -> text::Text<T> {
    text::Text {
        content,
        bounds,
        size: FONT_SIZE,
        line_height: text::LineHeight::Absolute(LINE_HEIGHT),
        font: Font::MONOSPACE,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Auto,
        wrapping: text::Wrapping::WordOrGlyph,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_LOG_LINE_LIMIT;

    fn line(text: &str) -> LogLine {
        LogLine {
            text: text.into(),
            is_command: false,
            failure: None,
        }
    }

    #[tokio::test]
    async fn marks_only_the_failed_command_and_its_wrapped_output() {
        use crate::{command_runner::CommandRunner, session_log::FailureReason};
        use iced::advanced::renderer::Headless;
        use tokio::{process::Command, sync::mpsc};

        let (sender, mut journal) = mpsc::channel(8);
        let runner = CommandRunner::new(sender);
        let failed = runner.trace_command();
        let other = runner.trace_command();
        failed.log_command(&Command::new("failed")).await;
        other.log_command(&Command::new("other")).await;
        failed
            .log_output_line(b"a diagnostic long enough to wrap across multiple visual rows")
            .await;

        let mut log = Log::default();
        log.append(
            std::iter::from_fn(|| journal.try_recv().ok()),
            DEFAULT_LOG_LINE_LIMIT,
        );
        let width = 120;
        let height = log.layout(width as f32 - spacing::MD * 2.0);
        let size = Size::new(width, (height + spacing::MD * 2.0).ceil() as u32);
        let viewport = Rectangle::with_size(Size::new(size.width as f32, size.height as f32));
        let bounds = viewport.shrink(spacing::MD);
        assert!(height as f64 - log.lines[2].top > f64::from(LINE_HEIGHT.0));

        let rows = [
            bounds.y + 2.0,
            bounds.y + log.lines[1].top as f32 + 2.0,
            bounds.y + height - 2.0,
        ];
        let mut renderer =
            <Renderer as Headless>::new(Font::DEFAULT, Pixels(13.0), Some("tiny-skia"))
                .await
                .expect("software renderer");
        let mut markers = || {
            renderer.reset(viewport);
            log.draw(&mut renderer, bounds, viewport, false);
            let pixels = renderer.screenshot(size, 1.0, colors::BG_DARK);
            rows.map(|y| {
                let row_start = 4 * y as usize * size.width as usize;
                let gutter_end = row_start + 4 * spacing::MD as usize;
                pixels[row_start..gutter_end]
                    .chunks_exact(4)
                    .take_while(|&pixel| pixel == colors::DANGER.into_rgba8())
                    .count()
            })
        };
        assert_eq!(markers(), [0, 0, 0]);
        runner
            .fail_actions([None], failed.command_log(), FailureReason::CommandFailed)
            .await;
        assert_eq!(markers(), [3, 0, 3]);
    }

    #[tokio::test]
    async fn navigating_moves_the_strong_highlight_and_keeps_other_matches_dim() {
        use iced::advanced::renderer::Headless;

        let mut renderer =
            <Renderer as Headless>::new(Font::DEFAULT, Pixels(13.0), Some("tiny-skia"))
                .await
                .expect("software renderer");
        let mut log = Log::default();
        log.append([line("hit HIT"), line("hit")], DEFAULT_LOG_LINE_LIMIT);
        log.set_query("hit".into());
        let size = Size::new(100, 40);
        let viewport = Rectangle::with_size(Size::new(size.width as f32, size.height as f32));
        log.layout(viewport.width);

        let strong = colors::HIGHLIGHT.into_rgba8();
        let dim = colors::BORDER_MUTED.into_rgba8();
        for expected in [[strong, dim, dim], [dim, strong, dim], [dim, dim, strong]] {
            renderer.reset(viewport);
            log.draw(&mut renderer, viewport, viewport, false);
            let pixels = renderer.screenshot(size, 1.0, colors::BG_DARK);
            let mut highlights = Vec::new();
            for y in [1, LINE_HEIGHT.0.ceil() as usize + 1] {
                let width = size.width as usize;
                let row = &pixels[4 * y * width..4 * (y + 1) * width];
                let mut previous = None;
                for pixel in row.chunks_exact(4) {
                    if (pixel == strong || pixel == dim) && previous != Some(pixel) {
                        highlights.push(pixel);
                    }
                    previous = Some(pixel);
                }
            }
            assert_eq!(highlights, expected);
            log.search.as_mut().unwrap().advance(true);
        }
    }

    #[test]
    fn search_tracks_literal_matches_as_the_journal_grows_and_trims() {
        let mut log = Log::default();
        log.append([line("Ж.ж. ж!")], DEFAULT_LOG_LINE_LIMIT);
        log.set_query("ж.".into());
        let search = log.search.as_mut().unwrap();
        assert_eq!(search.count(), (1, 2));
        search.advance(false);
        assert_eq!(search.selected().unwrap().bytes, 3..6);
        search.advance(true);
        assert_eq!(search.count(), (1, 2));

        log.append([line("Ж.")], DEFAULT_LOG_LINE_LIMIT);
        let search = log.search.as_mut().unwrap();
        search.advance(false);
        assert_eq!(search.count(), (3, 3));
        log.append(
            (0..DEFAULT_LOG_LINE_LIMIT.get() - 1).map(|_| line("")),
            DEFAULT_LOG_LINE_LIMIT,
        );
        let search = log.search.as_ref().unwrap();
        assert_eq!(search.count(), (1, 1));
        assert_eq!(search.selected().unwrap().line, 1);
        log.append([line("no match")], DEFAULT_LOG_LINE_LIMIT);
        assert_eq!(log.search.as_ref().unwrap().count(), (0, 0));
        log.append([line("ж.")], DEFAULT_LOG_LINE_LIMIT);
        assert_eq!(log.search.as_ref().unwrap().count(), (1, 1));
        log.set_query(String::new());
        assert_eq!(log.search.as_ref().unwrap().count(), (0, 0));
    }
}
