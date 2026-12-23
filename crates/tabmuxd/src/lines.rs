//! Plain text of what a terminal printed, for saving.
use crate::history::Part;
use std::num::NonZeroU16;
use tabmux_protocol::TermSize;
use vt100::Parser;

const SCROLLBACK: usize = 2000;

pub fn screen(size: TermSize) -> Parser {
    Parser::new(at_least_one(size.rows), at_least_one(size.cols), SCROLLBACK)
}

pub fn at_least_one(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

/// Everything on a screen and above it.
pub fn on_screen(parser: &mut Parser) -> Vec<String> {
    let mut lines = Lines::read(parser);
    lines.above.append(&mut lines.shown);
    lines.above
}

/// Everything that was printed, in whichever sizes. A screen forgets what no longer
/// fits when it gets narrower. So every width gets one of its own here, which starts
/// with what the last one showed.
pub fn printed(parts: &[Part]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut last: Option<(Parser, TermSize)> = None;
    for Part { size, bytes } in parts {
        let mut parser = match last {
            None => screen(*size),
            Some((mut parser, before)) if before.cols == size.cols => {
                let rows = at_least_one(size.rows);
                parser.screen_mut().set_size(rows, at_least_one(size.cols));
                parser
            }
            Some((mut parser, _)) => {
                let mut shown = Lines::read(&mut parser);
                lines.append(&mut shown.above);
                shown.show_on(*size)
            }
        };
        parser.process(bytes);
        last = Some((parser, *size));
    }
    if let Some((mut parser, _)) = last {
        lines.append(&mut on_screen(&mut parser));
    }
    lines
}

/// Lines as they were printed, without the breaks that the edge of the screen made.
struct Lines {
    above: Vec<String>,
    shown: Vec<String>,
    /// The line that the cursor is in, of those shown, and how far.
    cursor: (usize, usize),
}

impl Lines {
    fn read(parser: &mut Parser) -> Self {
        let (height, width) = parser.screen().size();
        let (height, width) = (height.get(), width.get());
        let (cursor_row, cursor_col) = parser.screen().cursor_position();
        let above = scrolled_off(parser);
        let cursor_row = above + usize::from(cursor_row);

        let mut lines = vec![String::new()];
        let mut rows_in_line = 0;
        let mut first_shown = 0;
        let mut cursor = (0, 0);
        for row in 0..above + usize::from(height) {
            // The view moves up over the lines above, and then stays at the end.
            let offset = above.saturating_sub(row);
            parser.screen_mut().set_scrollback(offset);
            let (text, wraps) = read_row(parser.screen(), (row + offset - above) as u16, width);
            if row == above {
                first_shown = lines.len() - 1;
            }
            if row == cursor_row {
                let before = rows_in_line * usize::from(width);
                cursor = (lines.len() - 1, before + usize::from(cursor_col));
            }
            if let Some(line) = lines.last_mut() {
                line.push_str(&text);
            }
            if wraps {
                rows_in_line += 1;
            } else {
                rows_in_line = 0;
                lines.push(String::new());
            }
        }
        parser.screen_mut().set_scrollback(0);

        while lines.len() > cursor.0 + 1 && lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        let shown = lines.split_off(first_shown);
        Self {
            above: lines,
            shown,
            cursor: (cursor.0 - first_shown, cursor.1),
        }
    }

    /// A screen of another size with the same lines and the cursor at the same place.
    fn show_on(&self, size: TermSize) -> Parser {
        let mut parser = screen(size);
        let (line, col) = self.cursor;
        let text = &self.shown[line];
        let split = text
            .char_indices()
            .nth(col)
            .map_or(text.len(), |(at, _)| at);
        let (before, after) = text.split_at(split);

        let mut head = self.shown[..line].join("\r\n");
        if line > 0 {
            head.push_str("\r\n");
        }
        head.push_str(before);
        head.extend(std::iter::repeat_n(' ', col - before.chars().count()));
        parser.process(head.as_bytes());

        let (row, col) = parser.screen().cursor_position();
        let above = scrolled_off(&mut parser);
        let mut tail = after.to_string();
        for line in &self.shown[line + 1..] {
            tail.push_str("\r\n");
            tail.push_str(line);
        }
        parser.process(tail.as_bytes());
        let moved = scrolled_off(&mut parser) - above;
        let row = usize::from(row).saturating_sub(moved);
        parser.process(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
        parser
    }
}

/// How many rows went off the top of the screen.
fn scrolled_off(parser: &mut Parser) -> usize {
    parser.screen_mut().set_scrollback(usize::MAX);
    let rows = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(0);
    rows
}

/// The text of a row, and whether it goes on in the next one.
fn read_row(screen: &vt100::Screen, row: u16, width: u16) -> (String, bool) {
    let mut text = String::new();
    for col in 0..width {
        let Some(cell) = screen.cell(row, col).filter(|c| !c.is_wide_continuation()) else {
            continue;
        };
        let contents = cell.contents();
        text.push_str(if contents.is_empty() { " " } else { contents });
    }
    let wraps = screen.row_wrapped(row);
    if !wraps {
        text.truncate(text.trim_end().len());
    }
    (text, wraps)
}
