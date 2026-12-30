//! The order a page's lines are read in.
//!
//! Most PDFs write their text in the order it is read, and then a line is what is
//! on one baseline. Two kinds of page need more:
//!
//! - [`boxes`]: a poster or canvas, with headings side by side and text under each,
//!   often written in any order. Every line goes to the heading it is under.
//! - [`tables`]: rows of cells, a cell of several lines in a narrow column. A row is
//!   one line, its cells apart by [`BETWEEN_CELLS`].

use super::{BULLETS, Glyph, Line, first_word, is_broken, is_marker, join, most_common};

/// What is between the cells of a table's row.
const BETWEEN_CELLS: &str = " | ";
/// Room between letters, in ems, that is more than between words.
const APART: f64 = 1.2;
/// The narrowest box, in ems, whose full lines show that a paragraph goes on.
const BOX_COLUMN: f64 = 12.0;
/// The most lines a table's cell has: more is a column of text.
const CELL_LINES: usize = 6;

/// The lines of a page in the order they are read, and the pieces of them that
/// stand apart, for drawing them where they are. `written` is the letters of each
/// baseline, in the file's order.
pub(super) fn arrange(written: Vec<Vec<Glyph>>) -> (Vec<Line>, Vec<Line>) {
    let mut whole = Vec::new();
    let mut parts = Vec::new();
    for glyphs in written {
        let apart: Vec<Line> = split(&glyphs).into_iter().filter_map(Line::of).collect();
        if apart.len() == 1 {
            whole.push(apart[0].clone());
            parts.push(apart);
        } else if let Some(line) = Line::of(glyphs) {
            whole.push(line);
            parts.push(apart);
        }
    }
    let lines = boxes(&whole, &parts).unwrap_or_else(|| tables(whole, &parts));
    (lines, parts.into_iter().flatten().collect())
}

/// The letters of one baseline, split where there is more than a space between.
fn split(glyphs: &[Glyph]) -> Vec<Vec<Glyph>> {
    let mut glyphs = glyphs.to_vec();
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut out: Vec<Vec<Glyph>> = Vec::new();
    let mut end = f64::NEG_INFINITY;
    for glyph in glyphs {
        let blank = glyph.text.trim().is_empty();
        if !blank && glyph.x - end > APART * glyph.size {
            out.push(Vec::new());
        }
        if !blank {
            end = glyph.end.max(end);
        }
        if let Some(part) = out.last_mut() {
            part.push(glyph);
        }
    }
    out
}

// ---- Boxes --------------------------------------------------------------------

struct Group {
    head: Line,
    /// Its text, with its place in the file, and how far down it goes.
    lines: Vec<(usize, Line)>,
    low: f64,
    /// The row of headings it is in, and what of the width it has there: up to half
    /// way to the headings beside it, as a heading can be centred over its text.
    row: usize,
    from: f64,
    to: f64,
}

/// The lines of a page of boxes ([`are_boxes`]): three headings or more stand beside
/// another, and the file does not write each with its text. `None` for any other
/// page.
fn boxes(whole: &[Line], parts: &[Vec<Line>]) -> Option<Vec<Line>> {
    let all = || parts.iter().flatten();
    let body = most_common(all().map(|l| (l.size, l.text.len())))?;
    let is_head = |l: &Line| l.size >= 1.25 * body;
    let beside = |a: &Line, b: &Line| {
        (a.y - b.y).abs() < 0.5 * a.size && (a.x > b.end + body || b.x > a.end + body)
    };
    let heads: Vec<&Line> = all().filter(|l| is_head(l)).collect();
    if heads.len() > 200
        || heads
            .iter()
            .filter(|a| heads.iter().any(|b| beside(a, b)))
            .count()
            < 3
    {
        return None;
    }
    let joined = parts
        .iter()
        .any(|row| row.iter().filter(|l| is_head(l)).count() > 1);
    // Back up to somewhere that is not the next column.
    let back = whole
        .windows(2)
        .filter(|w| w[1].y > w[0].y + w[0].size && w[1].x < w[0].end)
        .count();
    if !joined && back < 3 {
        return None;
    }

    let mut rest: Vec<(usize, Line)> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut heads: Vec<(usize, Line)> = Vec::new();
    for (i, line) in all().enumerate() {
        let to = if is_head(line) { &mut heads } else { &mut rest };
        to.push((i, line.clone()));
    }
    heads.sort_by(|a, b| b.1.y.total_cmp(&a.1.y));
    for (_, head) in heads {
        // The next line of a heading.
        let over = groups.iter_mut().find(|g| {
            let gap = g.low - head.y;
            (g.head.x - head.x).abs() < head.size
                && (g.head.size - head.size).abs() < 0.08 * head.size
                && gap > 0.0
                && gap < 2.0 * head.size
        });
        match over {
            Some(group) => {
                join(&mut group.head.text, &head.text);
                group.head.end = group.head.end.max(head.end);
                group.low = head.y;
            }
            None => groups.push(Group {
                low: head.y,
                head: Line {
                    alone: true,
                    ..head
                },
                lines: Vec::new(),
                row: 0,
                from: f64::NEG_INFINITY,
                to: f64::INFINITY,
            }),
        }
    }

    // Row by row, each from the left.
    for i in 1..groups.len() {
        let (over, head) = (&groups[i - 1], &groups[i].head);
        let lower = over.head.y - head.y > 0.5 * head.size;
        groups[i].row = over.row + usize::from(lower);
    }
    groups.sort_by(|a, b| a.row.cmp(&b.row).then(a.head.x.total_cmp(&b.head.x)));
    for i in 1..groups.len() {
        if groups[i - 1].row == groups[i].row {
            let half = (groups[i - 1].head.end + groups[i].head.x) / 2.0;
            groups[i - 1].to = half;
            groups[i].from = half;
        }
    }

    let mut loose: Vec<(usize, Line)> = Vec::new();
    rest.sort_by(|a, b| b.1.y.total_cmp(&a.1.y));
    for (i, line) in rest {
        let gap = |g: &Group| g.low - line.y;
        // The box straight above, or else the one nearest above that starts left
        // of it: a second column in a wide box.
        let above = |g: &&mut Group| gap(g) > -0.5 * body && g.head.y > line.y;
        let straight = groups
            .iter_mut()
            .filter(above)
            .filter(|g| (g.from..g.to).contains(&line.x) && gap(g) < 8.0 * body)
            .min_by(|a, b| gap(a).total_cmp(&gap(b)));
        let found = match straight {
            Some(group) => Some(group),
            None => groups
                .iter_mut()
                .filter(above)
                .filter(|g| g.head.x < line.x + body)
                .min_by(|a, b| {
                    let tier = |g: &Group| (gap(g) / (3.0 * body)).round();
                    tier(a)
                        .total_cmp(&tier(b))
                        .then(b.head.x.total_cmp(&a.head.x))
                }),
        };
        match found {
            Some(group) => {
                group.low = group.low.min(line.y);
                group.lines.push((i, line));
            }
            None => loose.push((i, line)),
        }
    }

    if !are_boxes(&groups, loose.len()) {
        return None;
    }
    let mut out = paragraphs_of(loose);
    for group in groups {
        out.push(group.head);
        out.extend(paragraphs_of(group.lines));
    }
    Some(out)
}

/// Whether the headings are titles of boxes, not large text that runs on or the
/// labels of a drawing: short, most of them beside another, most of those with text
/// under them, and hardly any text under none.
fn are_boxes(groups: &[Group], loose: usize) -> bool {
    let beside = || {
        groups
            .iter()
            .filter(|g| g.from.is_finite() || g.to.is_finite())
    };
    let (count, titled) = (
        beside().count(),
        beside().filter(|g| !g.lines.is_empty()).count(),
    );
    let head: usize = groups.iter().map(|g| g.head.text.len()).sum();
    let lines = || groups.iter().flat_map(|g| &g.lines);
    let text: usize = lines().map(|(_, l)| l.text.len()).sum();
    titled >= 3
        && titled * 3 >= count * 2
        && count * 2 >= groups.len()
        && head * 7 <= (head + text) * 2
        && groups.iter().all(|g| g.head.text.chars().count() <= 60)
        && loose * 10 <= lines().count() + loose
}

/// The lines of one box, in the file's order, those of one paragraph put together.
/// Each is then a paragraph ([`Line::alone`]).
fn paragraphs_of(mut lines: Vec<(usize, Line)>) -> Vec<Line> {
    lines.sort_by_key(|(i, _)| *i);
    let column = lines.iter().map(|(_, l)| l.end).fold(0.0, f64::max);
    let mut out: Vec<Line> = Vec::new();
    // Where the last paragraph's last line ends.
    let mut end = 0.0;
    for (_, line) in lines {
        let goes_on = out.last().is_some_and(|last| {
            let em = last.size;
            let gap = last.y - line.y;
            // The rest of the line, written apart.
            if gap.abs() < 0.3 * em && line.x > end && line.x - end < 3.0 * em {
                return true;
            }
            let below = gap > 0.0
                && gap < 1.8 * em
                && (line.x - last.x).abs() < em
                && (line.size - em).abs() < 0.08 * em;
            let marked = BULLETS.contains(&first_word(&line.text));
            // The next word had no room, which in a very narrow column says nothing.
            let full = column - last.x >= BOX_COLUMN * em
                && end + em + (line.first_end - line.x) >= column;
            below
                && !marked
                && (is_broken(&last.text, &line.text)
                    || (!last.text.ends_with(['?', '!', ':'])
                        && (full || in_sentence(&last.text, &line.text))))
        });
        end = line.end;
        match out.last_mut() {
            Some(last) if goes_on => {
                join(&mut last.text, &line.text);
                last.end = last.end.max(line.end);
                last.y = line.y;
            }
            _ => out.push(Line {
                alone: true,
                ..line
            }),
        }
    }
    out
}

/// Whether `next` goes on in a sentence that `text` started: it has no capital, and
/// `text`, which has one, does not end.
pub(super) fn in_sentence(text: &str, next: &str) -> bool {
    next.starts_with(char::is_lowercase)
        && !text.starts_with(char::is_lowercase)
        && !text.ends_with(['.', '!', '?', ':', ';'])
}

// ---- Tables -------------------------------------------------------------------

struct Row {
    /// The first line of it.
    from: usize,
    top: f64,
    low: f64,
    cells: Vec<Cell>,
}

struct Cell {
    line: Line,
    lines: usize,
}

/// `whole` with the rows of its tables each one line. Only a table with a cell of
/// several lines changes: the rows of any other are lines already.
fn tables(whole: Vec<Line>, parts: &[Vec<Line>]) -> Vec<Line> {
    let mut out = Vec::with_capacity(whole.len());
    let mut i = 0;
    while i < whole.len() {
        let (rows, used) = rows_at(&parts[i..]);
        if is_table(&rows) {
            out.extend(rows.into_iter().map(row_line));
        } else {
            out.extend_from_slice(&whole[i..i + used]);
        }
        i += used;
    }
    out
}

/// The rows of cells that `parts` starts with, and how many lines they take, at
/// least one.
fn rows_at(parts: &[Vec<Line>]) -> (Vec<Row>, usize) {
    let mut rows: Vec<Row> = Vec::new();
    let mut used = parts.len();
    'lines: for (k, line) in parts.iter().enumerate() {
        for (j, part) in line.iter().enumerate() {
            let em = part.size;
            let start = |rows: &mut Vec<Row>| {
                rows.push(Row {
                    from: k,
                    top: part.y,
                    low: part.y,
                    cells: vec![Cell {
                        line: part.clone(),
                        lines: 1,
                    }],
                });
            };
            let Some(row) = rows.last_mut() else {
                start(&mut rows);
                continue;
            };
            let count = row.cells.len();
            let second = row.cells.get(1).map(|c| c.line.x);
            let cell = row.cells.last_mut().expect("a row has a cell");
            let gap = cell.line.y - part.y;
            let same_size = (cell.line.size - em).abs() < 0.3 * em;
            if same_size
                && (part.x - cell.line.x).abs() < 0.5 * em
                && gap > 0.0
                && gap < 2.0 * em
                && cell.lines < CELL_LINES
                && line.len() == 1
            {
                join(&mut cell.line.text, &part.text);
                cell.line.end = cell.line.end.max(part.end);
                cell.line.y = part.y;
                cell.lines += 1;
                row.low = row.low.min(part.y);
            } else if same_size && part.x > cell.line.end && (part.y - row.top).abs() < 0.5 * em {
                row.cells.push(Cell {
                    line: part.clone(),
                    lines: 1,
                });
            } else if j == 0 && count > 1 && part.y < row.low && second.is_some_and(|x| part.x < x)
            {
                start(&mut rows);
            } else {
                // What the line is in is no row of this table.
                used = if j == 0 { k } else { row.from };
                if j > 0 {
                    rows.pop();
                }
                break 'lines;
            }
        }
    }
    if let Some(row) = rows.last()
        && row.cells.len() < 2
    {
        used = row.from;
        rows.pop();
    }
    (rows, used.max(1))
}

fn is_table(rows: &[Row]) -> bool {
    if rows.len() < 3 || !rows.iter().flat_map(|r| &r.cells).any(|c| c.lines > 1) {
        return false;
    }
    // A list is a column of markers, or of short numbers, and a column of text.
    let marked = rows
        .iter()
        .filter(|r| {
            let text = &r.cells[0].line.text;
            is_marker(first_word(text)) || text.chars().count() <= 3
        })
        .count();
    if marked * 2 >= rows.len() {
        return false;
    }
    let widest = rows
        .iter()
        .max_by_key(|r| r.cells.len())
        .expect("three rows");
    let in_column = |cell: &Cell| {
        let em = cell.line.size;
        widest
            .cells
            .iter()
            .any(|c| (c.line.x - cell.line.x).abs() < em || (c.line.end - cell.line.end).abs() < em)
    };
    let cells = || rows.iter().flat_map(|r| &r.cells);
    cells().filter(|c| in_column(c)).count() * 10 >= cells().count() * 8
}

fn row_line(row: Row) -> Line {
    let text: Vec<String> = row.cells.iter().map(|c| c.line.text.clone()).collect();
    let end = row.cells.last().map_or(0.0, |c| c.line.end);
    let first = row.cells.into_iter().next().expect("a row has a cell").line;
    Line {
        text: text.join(BETWEEN_CELLS),
        end,
        y: row.top,
        second: None,
        alone: true,
        ..first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` at `x`, `y`, each letter half as wide as it is high.
    fn at(x: f64, y: f64, size: f64, text: &str) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(n, c)| Glyph {
                x: x + size / 2.0 * n as f64,
                end: x + size / 2.0 * (n + 1) as f64,
                y,
                size,
                text: c.to_string(),
            })
            .collect()
    }

    fn read(written: Vec<Vec<Glyph>>) -> Vec<String> {
        arrange(written).0.into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn a_page_of_boxes_reads_box_by_box() {
        // Headings on one line, a heading's lines apart, text in any order.
        let mut heads = at(300.0, 700.0, 20.0, "Second");
        heads.extend(at(600.0, 700.0, 20.0, "Third"));
        let mut texts = at(50.0, 640.0, 10.0, "Why does the first?");
        texts.extend(at(600.0, 640.0, 10.0, "Under the third."));
        assert_eq!(
            read(vec![
                at(50.0, 760.0, 40.0, "Title"),
                heads,
                at(300.0, 670.0, 10.0, "What the second one is about,"),
                at(300.0, 658.0, 10.0, "over two lines."),
                texts,
                at(50.0, 670.0, 20.0, "one"),
                at(50.0, 700.0, 20.0, "First"),
            ]),
            [
                "Title",
                "First one",
                "Why does the first?",
                "Second",
                "What the second one is about, over two lines.",
                "Third",
                "Under the third.",
            ]
        );
    }

    #[test]
    fn large_text_beside_other_text_is_no_box() {
        // Labels of a drawing: large, side by side, and nothing under them.
        let mut labels = at(50.0, 700.0, 20.0, "Left");
        labels.extend(at(300.0, 700.0, 20.0, "Middle"));
        labels.extend(at(600.0, 700.0, 20.0, "Right"));
        let text = "A caption that is longer than all of the labels together.";
        let read = read(vec![at(50.0, 760.0, 10.0, text), labels]);
        assert_eq!(read, [text, "Left Middle Right"]);
    }

    #[test]
    fn a_row_of_a_table_is_one_line() {
        let mut head = at(50.0, 700.0, 10.0, "Name");
        head.extend(at(200.0, 700.0, 10.0, "Dates"));
        head.extend(at(350.0, 700.0, 10.0, "Place"));
        let mut last = at(50.0, 640.0, 10.0, "Short");
        last.extend(at(200.0, 640.0, 10.0, "May 1"));
        last.extend(at(350.0, 640.0, 10.0, "Ghent"));
        assert_eq!(
            read(vec![
                at(50.0, 740.0, 10.0, "A line of text before it."),
                head,
                at(50.0, 670.0, 10.0, "A long"),
                at(50.0, 658.0, 10.0, "name"),
                at(200.0, 670.0, 10.0, "October 1,"),
                at(200.0, 658.0, 10.0, "2026"),
                at(350.0, 670.0, 10.0, "Brussels"),
                last,
                at(50.0, 600.0, 10.0, "And after."),
            ]),
            [
                "A line of text before it.",
                "Name | Dates | Place",
                "A long name | October 1, 2026 | Brussels",
                "Short | May 1 | Ghent",
                "And after.",
            ]
        );
    }

    #[test]
    fn a_list_and_two_columns_of_text_are_no_table() {
        let item = |y: f64| {
            let mut line = at(50.0, y, 10.0, "•");
            line.extend(at(70.0, y, 10.0, "Text of an item"));
            vec![line, at(70.0, y - 12.0, 10.0, "over two lines")]
        };
        let list: Vec<_> = [700.0, 670.0, 640.0].into_iter().flat_map(item).collect();
        assert_eq!(read(list).len(), 6);
        let column = |x: f64| (0..20).map(move |n| at(x, 700.0 - 12.0 * n as f64, 10.0, "Words"));
        let columns: Vec<_> = column(50.0).chain(column(300.0)).collect();
        assert_eq!(read(columns).len(), 40);
    }
}
