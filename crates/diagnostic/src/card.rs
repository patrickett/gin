//! A diagnostic on a terminal: a card with the source as an editor shows it, then what is wrong.
//!
//! Every card has the same width. A long source line is cut around its marks, `<` and `>`
//! showing where, and other text wraps.

use crate::output::ReportedFile;
use crate::render::{Mark, marks, rows};
use crate::{Category, Diagnostic, code::Code, source_position};
use std::path::Path;
use unicode_width::UnicodeWidthChar;

const TAB: usize = 4;
const BEFORE_MARK: usize = 8;
const FRAME: &str = "2";
const PLAIN: &str = "";
const INFO: &str = "1;34";
const BOLD: &str = "1";
const NAME: &str = "1;36";
const WHY: &str = "36";
const WHY_CODE: &str = "30;46";
const PLACE: &str = "34";

#[derive(Clone, Copy)]
pub(crate) struct Card {
    pub width: usize,
    pub color: bool,
}

type Cell = (char, &'static str);

fn cells(text: &str, style: &'static str) -> Vec<Cell> {
    text.chars().map(|character| (character, style)).collect()
}

fn repeated(character: char, count: usize, style: &'static str) -> Vec<Cell> {
    vec![(character, style); count]
}

fn columns(cells: &[Cell]) -> usize {
    cells.iter().map(|(character, _)| width(*character)).sum()
}

fn width(character: char) -> usize {
    character.width().unwrap_or(0)
}

/// Tabs become spaces and control characters one space, so a cell is what it occupies.
fn source_cells(text: &str) -> Vec<Cell> {
    let mut out = Vec::new();
    for character in text.chars() {
        match character {
            '\t' => out.extend(repeated(' ', TAB, PLAIN)),
            control if control.is_control() => out.push((' ', PLAIN)),
            other => out.push((other, PLAIN)),
        }
    }
    out
}

/// A mark in the columns of its line.
struct Placed<'a> {
    start: usize,
    end: usize,
    label: &'a str,
    primary: bool,
}

/// The columns of a source line that fit in the card.
struct Window {
    from: usize,
    to: usize,
}

impl Window {
    fn around(marks: &[Placed<'_>], room: usize) -> Self {
        let first = marks.iter().map(|mark| mark.start).min().unwrap_or(0);
        let last = marks.iter().map(|mark| mark.end).max().unwrap_or(0);
        let from = if last < room {
            0
        } else {
            (last + BEFORE_MARK - room).min(first.saturating_sub(BEFORE_MARK))
        };
        Self {
            from,
            to: from + room,
        }
    }

    fn cut(&self, line: &[Cell]) -> Vec<Cell> {
        let more = columns(line) > self.to;
        let from = self.from + usize::from(self.from > 0);
        let to = self.to - usize::from(more);
        let mut out = Vec::new();
        if self.from > 0 {
            out.push(('<', PLACE));
        }
        let mut column = 0;
        for &(character, style) in line {
            let end = column + width(character);
            if column >= from && end <= to {
                out.push((character, style));
            } else if column < to && end > from {
                let shown = end.min(to) - column.max(from);
                out.extend(repeated(' ', shown, style));
            }
            column = end;
        }
        if more {
            out.push(('>', PLACE));
        }
        out
    }

    fn place(&self, mark: &Placed<'_>) -> (usize, usize) {
        let room = self.to - self.from;
        let start = mark.start.saturating_sub(self.from).min(room - 1);
        let end = mark.end.saturating_sub(self.from).clamp(start + 1, room);
        (start, end)
    }
}

impl Card {
    pub(crate) fn located(
        self,
        diagnostic: &Diagnostic,
        source: &str,
        file: ReportedFile<'_>,
    ) -> String {
        let mut marks = marks(diagnostic, source);
        if marks[0].label.is_empty() {
            marks[0].label = &diagnostic.message;
        }
        let (line, column) = source_position(source, marks[0].span.start());
        let place = format!(":{line}:{column}");
        let start = self.start('┌', diagnostic.category, file);
        let mut out = self.top(start, file, &place, Some(line), '┐');
        let numbers = self.source(&mut out, diagnostic.category, source, &marks);
        let mut bottom = cells("└", FRAME);
        bottom.extend(repeated('─', numbers, FRAME));
        bottom.push(('┴', FRAME));
        let end = cells(&format!("{}┘", diagnostic.code.name()), FRAME);
        let fill = self.width - columns(&bottom) - columns(&end);
        bottom.extend(repeated('─', fill, FRAME));
        bottom.extend(end);
        self.line(&mut out, &bottom);
        if marks[0].label != diagnostic.message {
            self.titled(
                &mut out,
                "info: ",
                INFO,
                self.prose(&diagnostic.message, BOLD),
            );
        }
        for (title, style, text) in [
            ("fact: ", FRAME, &diagnostic.known),
            ("help: ", "1;32", &diagnostic.help),
        ] {
            let text = text.as_deref().map_or("", str::trim);
            if !text.is_empty() {
                self.titled(&mut out, title, style, self.prose(text, PLAIN));
            }
        }
        out.push('\n');
        out
    }

    pub(crate) fn unlocated(
        self,
        category: Category,
        code: &str,
        message: &str,
        file: ReportedFile<'_>,
    ) -> String {
        let mut start = self.start('─', category, file);
        start.extend(cells(&format!("─{code}"), FRAME));
        let mut out = self.top(start, file, "", None, '─');
        self.titled(&mut out, "info: ", INFO, self.prose(message, BOLD));
        out.push('\n');
        out
    }

    fn start(self, corner: char, category: Category, file: ReportedFile<'_>) -> Vec<Cell> {
        let mut start = vec![(corner, FRAME)];
        start.extend(cells(&category.as_str().to_uppercase(), category.color()));
        if file.dependency {
            start.extend(cells("─dependency", FRAME));
        }
        start
    }

    fn top(
        self,
        mut start: Vec<Cell>,
        file: ReportedFile<'_>,
        place: &str,
        line: Option<usize>,
        corner: char,
    ) -> String {
        let room = self.width - columns(&start) - "─{}┐".chars().count();
        let mut name = source_cells(&format!("{}{place}", file.name));
        if columns(&name) > room {
            while columns(&name) + 1 > room {
                name.remove(0);
            }
            name.insert(0, ('<', PLACE));
        }
        for cell in &mut name {
            cell.1 = PLACE;
        }
        start.extend(repeated('─', room + 1 - columns(&name), FRAME));
        start.push(('{', FRAME));
        let mut out = self.paint(&start);
        out.push_str(&link(file.name, line, &self.paint(&name)));
        self.line(&mut out, &[('}', FRAME), (corner, FRAME)]);
        out
    }

    /// The marked lines and one line around each. Returns the width of the line numbers.
    fn source(
        self,
        out: &mut String,
        category: Category,
        source: &str,
        marks: &[Mark<'_>],
    ) -> usize {
        let marked = rows(source, marks);
        let lines: Vec<&str> = source.lines().collect();
        let is_marked = |number| marked.iter().any(|row| row.number == number);
        let mut shown: Vec<usize> = marked
            .iter()
            .flat_map(|row| row.number.saturating_sub(1)..=row.number + 1)
            .filter(|number| is_marked(*number) || (1..=lines.len()).contains(number))
            .collect();
        shown.sort_unstable();
        shown.dedup();
        let content = |number: &usize| {
            is_marked(*number) || lines.get(number - 1).is_some_and(|l| !l.trim().is_empty())
        };
        let first = shown.iter().position(content).unwrap_or(0);
        let last = shown.iter().rposition(content).unwrap_or(0);
        let shown = &shown[first..=last];
        let numbers = shown[shown.len() - 1].to_string().len();
        let room = self.width - numbers - 4;

        let mut previous = shown[0];
        for &number in shown {
            if number == previous + 2 {
                let line = source_cells(lines[number - 2]);
                let number = format!("{:>numbers$}", number - 1);
                self.code(
                    out,
                    cells(&number, FRAME),
                    Window { from: 0, to: room }.cut(&line),
                );
            } else if number > previous + 2 {
                self.code(out, cells(&format!("{:>numbers$}", ":"), FRAME), Vec::new());
            }
            previous = number;
            let row = marked.iter().find(|row| row.number == number);
            let text = row.map_or_else(|| lines[number - 1], |row| row.text);
            let mut placed: Vec<Placed<'_>> = Vec::new();
            for (start, end, mark) in row.iter().flat_map(|row| &row.marks) {
                let start = columns(&source_cells(&text[..*start]));
                let end = columns(&source_cells(&text[..*end])).max(start + 1);
                placed.push(Placed {
                    start,
                    end,
                    label: mark.label,
                    primary: mark.primary,
                });
            }
            placed.sort_by_key(|mark| (mark.start, mark.end));
            let window = Window::around(&placed, room);
            let primary = placed.iter().any(|mark| mark.primary);
            let style = match (primary, placed.is_empty()) {
                (true, _) => "1;33",
                (false, false) => WHY,
                (false, true) => FRAME,
            };
            let line = highlighted(source_cells(text), &placed, category);
            let number = format!("{number:>numbers$}");
            self.code(out, cells(&number, style), window.cut(&line));
            for line in self.pointers(&placed, &window, category) {
                self.code(out, repeated(' ', numbers, PLAIN), line);
            }
        }
        numbers
    }

    /// Marks that do not touch share a line of `^`. The last has its label beside it, the others
    /// have theirs below.
    fn pointers(self, marks: &[Placed<'_>], window: &Window, category: Category) -> Vec<Vec<Cell>> {
        let room = window.to - window.from;
        let mut groups: Vec<Vec<&Placed<'_>>> = Vec::new();
        for mark in marks {
            let start = window.place(mark).0;
            let free = groups.iter_mut().find(|group| {
                let last = group.last().expect("a group starts with a mark");
                window.place(last).1 < start
            });
            match free {
                Some(group) => group.push(mark),
                None => groups.push(vec![mark]),
            }
        }
        let mut out = Vec::new();
        for group in groups {
            let mut line = Vec::new();
            let mut below = Vec::new();
            for (index, mark) in group.iter().enumerate() {
                let style = if mark.primary { category.color() } else { WHY };
                let symbol = if mark.primary || self.color { '^' } else { '-' };
                let (start, end) = window.place(mark);
                line.extend(repeated(' ', start - line.len(), PLAIN));
                line.extend(repeated(symbol, end - start, style));
                if mark.label.is_empty() {
                    continue;
                }
                let label = self.prose(mark.label, style);
                let size = columns(&label);
                if index + 1 == group.len() && end + 1 + size <= room && !mark.label.contains('\n')
                {
                    line.push((' ', PLAIN));
                    line.extend(label);
                } else {
                    let indent = start.min(room.saturating_sub(size));
                    for part in wrapped(&label, room - indent) {
                        let mut row = repeated(' ', indent, PLAIN);
                        row.extend(part);
                        below.push((index, row));
                    }
                }
            }
            out.push(line);
            below.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
            out.extend(below.into_iter().map(|(_, row)| row));
        }
        out
    }

    fn code(self, out: &mut String, number: Vec<Cell>, text: Vec<Cell>) {
        let mut line = number;
        line.extend([('│', FRAME), (' ', PLAIN)]);
        line.extend(text);
        self.row(out, line);
    }

    /// Text after its title. Further lines start where the text does.
    fn titled(self, out: &mut String, title: &str, style: &'static str, text: Vec<Cell>) {
        let mut before = cells(title, style);
        for part in wrapped(&text, self.width - before.len()) {
            let indent = repeated(' ', before.len(), PLAIN);
            let mut line = std::mem::replace(&mut before, indent);
            line.extend(part);
            self.line(out, &line);
        }
    }

    fn row(self, out: &mut String, content: Vec<Cell>) {
        let used = columns(&content);
        let mut line = cells("│", FRAME);
        line.extend(content);
        line.extend(repeated(' ', (self.width - 2).saturating_sub(used), PLAIN));
        line.push(('│', FRAME));
        self.line(out, &line);
    }

    fn line(self, out: &mut String, cells: &[Cell]) {
        out.push_str(&self.paint(cells));
        out.push('\n');
    }

    /// Color takes the place of the backticks around names.
    fn prose(self, text: &str, style: &'static str) -> Vec<Cell> {
        let paired = text.matches('`').count().is_multiple_of(2);
        let mut inside = false;
        let mut out = Vec::new();
        for character in text.chars() {
            match character {
                '`' if self.color && paired => inside = !inside,
                '\n' => out.push(('\n', PLAIN)),
                '\t' => out.extend(repeated(' ', TAB, PLAIN)),
                control if control.is_control() => out.push((' ', PLAIN)),
                other => out.push((other, if inside { NAME } else { style })),
            }
        }
        out
    }

    fn paint(self, cells: &[Cell]) -> String {
        let mut out = String::new();
        for run in cells.chunk_by(|a, b| a.1 == b.1) {
            let text: String = run.iter().map(|(character, _)| character).collect();
            if self.color && !run[0].1.is_empty() {
                out.push_str(&format!("\x1b[{}m{text}\x1b[0m", run[0].1));
            } else {
                out.push_str(&text);
            }
        }
        out
    }
}

fn highlighted(mut line: Vec<Cell>, marks: &[Placed<'_>], category: Category) -> Vec<Cell> {
    let end = marks.iter().map(|mark| mark.end).max().unwrap_or(0);
    let missing = end.saturating_sub(columns(&line));
    line.extend(repeated(' ', missing, PLAIN));
    let mut column = 0;
    for (character, style) in &mut line {
        let mut over = marks
            .iter()
            .filter(|mark| (mark.start..mark.end).contains(&column));
        if let Some(first) = over.next() {
            let primary = first.primary || over.any(|mark| mark.primary);
            *style = if primary {
                category.highlight()
            } else {
                WHY_CODE
            };
        }
        column += width(*character);
    }
    line
}

/// Lines of at most `room` columns, broken at spaces where there are any.
fn wrapped(text: &[Cell], room: usize) -> Vec<Vec<Cell>> {
    let room = room.max(2);
    let mut out = Vec::new();
    for paragraph in text.split(|(character, _)| *character == '\n') {
        let mut rest = paragraph;
        while columns(rest) > room {
            let mut used = 0;
            let fits = rest
                .iter()
                .take_while(|(character, _)| {
                    used += width(*character);
                    used <= room
                })
                .count();
            let space = rest[..=fits]
                .iter()
                .rposition(|(character, _)| *character == ' ')
                .filter(|at| rest[..*at].iter().any(|(character, _)| *character != ' '));
            let (line, after) = match space {
                Some(at) => (&rest[..at], &rest[at + 1..]),
                None => rest.split_at(fits),
            };
            out.push(line.to_vec());
            rest = after;
        }
        out.push(rest.to_vec());
    }
    out
}

/// `text` as a link to the file, if there is one. A terminal without links shows only `text`.
fn link(name: &str, line: Option<usize>, text: &str) -> String {
    let Ok(path) = Path::new(name).canonicalize() else {
        return text.to_owned();
    };
    let mut target = format!("file://{}", host());
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            target.push(char::from(byte));
        } else {
            target.push_str(&format!("%{byte:02X}"));
        }
    }
    if let Some(line) = line {
        target.push_str(&format!("#{line}"));
    }
    format!("\x1b]8;;{target}\x1b\\{text}\x1b]8;;\x1b\\")
}

#[cfg(unix)]
fn host() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

#[cfg(not(unix))]
fn host() -> String {
    String::new()
}
