//! Read a range of retained rows through vt100's movable viewport.

use super::Cell;

pub(super) struct History<'a> {
    screen: &'a mut vt100::Screen,
    saved_offset: usize,
    first: usize,
    live: usize,
}

impl<'a> History<'a> {
    pub fn new(screen: &'a mut vt100::Screen, first: usize) -> Self {
        let saved_offset = screen.scrollback();
        let live = first + screen.scrollback_len();
        Self {
            screen,
            saved_offset,
            first,
            live,
        }
    }

    fn last(&self) -> usize {
        self.live + usize::from(self.screen.size().0.get()) - 1
    }

    /// Make this row readable and return its viewport index.
    fn locate(&mut self, row: usize) -> u16 {
        let top = self.live - self.screen.scrollback();
        let height = usize::from(self.screen.size().0.get());
        if (top..top + height).contains(&row) {
            return (row - top) as u16;
        }
        self.screen.set_scrollback(self.live.saturating_sub(row));
        row.saturating_sub(self.live) as u16
    }

    pub fn text(&mut self, a: Cell, b: Cell) -> String {
        let (mut start, end) = if a <= b { (a, b) } else { (b, a) };
        start = start.max((self.first, 0));
        let mut result = String::new();
        for row in start.0..=end.0.min(self.last()) {
            let view = self.locate(row);
            let mut from = if row == start.0 { start.1 } else { 0 };
            if self
                .screen
                .cell(view, from)
                .is_some_and(|c| c.is_wide_continuation())
            {
                from = from.saturating_sub(1);
            }
            // History can contain rows printed before a resize to a narrower grid.
            let to = if row == end.0 {
                end.1.saturating_add(1)
            } else {
                u16::MAX
            };
            result.push_str(&self.screen.contents_between(view, from, view, to));
            if row < end.0 && !self.screen.row_wrapped(view) {
                result.push('\n');
            }
        }
        result
    }

    pub fn all_text(&mut self) -> String {
        // Drop unused screen padding below the cursor, retaining intentional
        // blank lines before it and any output drawn below it.
        let cursor = self.live + usize::from(self.screen.cursor_position().0);
        let mut last = self.last();
        while last > cursor {
            let view = self.locate(last);
            if !self
                .screen
                .contents_between(view, 0, view, u16::MAX)
                .is_empty()
            {
                break;
            }
            last -= 1;
        }
        self.text((self.first, 0), (last, u16::MAX))
    }

    pub fn link_at(&mut self, (row, col): Cell) -> Option<String> {
        let view = self.locate(row);
        let col = col - u16::from(self.screen.cell(view, col)?.is_wide_continuation());
        let glyph = self.screen.cell(view, col)?.contents();
        if glyph.trim().is_empty() {
            return None;
        }
        // Convert a character-cell position (including wide glyphs) to a byte
        // offset using the same text representation as the assembled line.
        let in_row = self.screen.contents_between(view, 0, view, col + 1).len() - glyph.len();
        let mut first = row;
        while first > self.first {
            let prev = self.locate(first - 1);
            if !self.screen.row_wrapped(prev) {
                break;
            }
            first -= 1;
        }
        let mut line = String::new();
        let mut hit = None;
        for r in first..=self.last() {
            let view = self.locate(r);
            if r == row {
                hit = Some(line.len() + in_row);
            }
            line.push_str(&self.screen.contents_between(view, 0, view, u16::MAX));
            if !self.screen.row_wrapped(view) {
                break;
            }
        }
        link_in_line(&line, hit?).map(str::to_owned)
    }
}

impl Drop for History<'_> {
    fn drop(&mut self) {
        self.screen.set_scrollback(self.saved_offset);
    }
}

/// Keep the displayed spelling for copying. Only add a scheme when opening.
pub(crate) fn browser_url(link: &str) -> String {
    if link
        .get(..10)
        .is_some_and(|s| s.eq_ignore_ascii_case("localhost:"))
    {
        format!("http://{link}")
    } else {
        link.to_owned()
    }
}

fn link_in_line(line: &str, hit: usize) -> Option<&str> {
    let delim = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`');
    let before = line[..hit].rsplit(delim).next().unwrap_or_default();
    let start = hit - before.len();
    let end = line[hit..].find(delim).map_or(line.len(), |i| hit + i);
    let token = &line[start..end];
    let lower = token.to_ascii_lowercase();
    let offset = ["https://", "http://", "localhost:"]
        .into_iter()
        .filter_map(|prefix| lower.find(prefix))
        .min()?;
    if offset > 0 && !token[..offset].ends_with(['(', '[', '{', '=', ':']) {
        return None;
    }
    let link = &token[offset..];
    let mut excess = [('(', ')'), ('[', ']'), ('{', '}')].map(|(open, close)| {
        (
            close,
            link.matches(close)
                .count()
                .saturating_sub(link.matches(open).count()),
        )
    });
    let link = link.trim_end_matches(|c| {
        if let Some((_, count)) = excess
            .iter_mut()
            .find(|(close, count)| *close == c && *count > 0)
        {
            *count -= 1;
            true
        } else {
            matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
        }
    });
    if !(start + offset..start + offset + link.len()).contains(&hit) {
        return None;
    }
    if lower[offset..].starts_with("localhost:") {
        link.get(10..)?
            .split(['/', '?', '#'])
            .next()?
            .parse::<u16>()
            .ok()?;
    }
    let url = url::Url::parse(&browser_url(link)).ok()?;
    url.has_host().then_some(link)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::nz;

    #[test]
    fn an_evicted_drag_anchor_clamps_to_the_oldest_retained_row() {
        let mut p = vt100::Parser::new_with_callbacks(
            nz(2),
            nz(10),
            2,
            crate::terminal::Replies::default(),
        );
        p.process(b"0\r\n1\r\n2\r\n\r\n4\r\n5");
        let first = p.callbacks().discarded[0];
        assert_eq!(first, 2);
        let mut history = History::new(p.screen_mut(), first);
        assert_eq!(history.all_text(), "2\n\n4\n5");
        assert_eq!(history.text((4, 0), (0, 0)), "2\n\n4");
    }

    #[test]
    fn finds_wrapped_links_by_display_cell_and_restores_view() {
        let mut p = vt100::Parser::new(nz(2), nz(10), 20);
        p.process("界 (https://localhost:8080/a(b)?q=%2F).\r\nnext".as_bytes());
        let screen = p.screen_mut();
        screen.set_scrollback(1);
        {
            let mut history = History::new(screen, 0);
            for cell in [(0, 4), (1, 0), (2, 2)] {
                assert_eq!(
                    history.link_at(cell).as_deref(),
                    Some("https://localhost:8080/a(b)?q=%2F")
                );
            }
            assert_eq!(history.link_at((0, 1)), None);
            assert_eq!(
                history.all_text(),
                "界 (https://localhost:8080/a(b)?q=%2F).\nnext"
            );
        }
        assert_eq!(screen.scrollback(), 1);
    }

    #[test]
    fn links_preserve_spelling_and_skip_surrounding_prose() {
        let line = "open (localhost:8080/P%2f?q=a&b=c), now";
        let expected = "localhost:8080/P%2f?q=a&b=c";
        assert_eq!(link_in_line(line, 12), Some(expected));
        assert_eq!(browser_url(expected), format!("http://{expected}"));
        for punctuation in [")", ",", " now"] {
            assert_eq!(link_in_line(line, line.find(punctuation).unwrap()), None);
        }
        for bad in [
            "prefixlocalhost:80",
            "localhost:80bad",
            "localhost:99999",
            "file:///tmp",
            "http://",
        ] {
            assert_eq!(link_in_line(bad, 0), None);
        }
        assert_eq!(
            link_in_line("HTTP://example.org/a(b).", 2),
            Some("HTTP://example.org/a(b)")
        );
    }
}
