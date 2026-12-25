//! Parsing of the Markdown documents that define IDs.
//!
//! Responsibilities: read requirements, design sections, evidence, manual test
//! cases, finished milestones and partly verified requirements, and check the
//! references among them.
//!
//! Does not own: tags in code (see `scan`) or the wording of the documents.
//!
//! Dependencies: `std` only.
//!
//! Constraints: only the table and heading shapes described in
//! `docs/process.md` (PS-02) are understood, not general Markdown. HTML
//! comments and fenced code blocks are ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::TraceError;
use crate::comments::{Fence, continues_list, starts_with_id};
use crate::scan::{is_digits, is_test_case_id, split_ids};

/// Requirement definitions, relative to the repository root.
const REQUIREMENTS: &str = "docs/requirements.md";
/// Design sections of the software, relative to the repository root.
const ARCHITECTURE: &str = "docs/architecture.md";
/// The process document: its requirements, design sections and records,
/// relative to the repository root.
const PROCESS: &str = "docs/process.md";
/// Evidence, manual tests and milestones, relative to the repository root.
const VERIFICATION: &str = "docs/verification.md";
/// First letters of requirement IDs, as listed in PS-02.
const REQUIREMENT_PREFIXES: [char; 5] = ['F', 'I', 'Q', 'T', PROCESS_PREFIX];
/// First letter of the IDs that belong to the process document (PS-02).
pub(crate) const PROCESS_PREFIX: char = 'P';
/// Digits in a requirement or design ID (`X-nn`, `DS-nn`, `PS-nn`), as used in PS-02.
const ID_DIGITS: usize = 2;
/// Section of the process document that defines requirements.
const PROCESS_REQUIREMENTS: &str = "Process requirements";
/// Line that lists the milestones whose requirements must be complete.
const FINISHED: &str = "Finished milestones:";
/// Start of the line that names requirements with only a part checked.
const PARTLY: &str = "Partly verified:";

/// One requirement row.
pub(crate) struct Requirement {
    /// Document that defines it, relative to the repository root.
    pub(crate) file: &'static str,
    /// Requirement text as written, so `\|` stays escaped for the matrix.
    pub(crate) title: String,
    /// Milestone cell, such as `M1` or `later`.
    pub(crate) milestone: String,
}

/// One `DS-nn` or `PS-nn` section.
pub(crate) struct Design {
    /// Document of the section, relative to the repository root.
    pub(crate) file: &'static str,
    /// GitHub anchor of the heading.
    pub(crate) anchor: String,
    /// Requirement IDs on the `Covers:` line.
    pub(crate) covers: Vec<String>,
}

/// One row of the manual test case table.
pub(crate) struct ManualCase {
    /// Document that defines it, relative to the repository root.
    pub(crate) file: &'static str,
    /// `TC-nnn` or `PT-nnn`, unique among manual cases.
    pub(crate) id: String,
    /// Requirement or design IDs that the case checks.
    pub(crate) verifies: Vec<String>,
    /// Whether the recorded result is `pass`.
    pub(crate) passed: bool,
    /// 1-based line in the verification document.
    pub(crate) line: usize,
}

/// Everything the documents define.
#[derive(Default)]
pub(crate) struct Docs {
    /// Requirements by ID; the map order is the matrix row order.
    pub(crate) requirements: BTreeMap<String, Requirement>,
    /// Design ID to section.
    pub(crate) designs: BTreeMap<String, Design>,
    /// IDs with evidence; `true` only if every row of the ID has `pass`.
    pub(crate) evidence: BTreeMap<String, bool>,
    /// IDs with at least one `fail` evidence row.
    pub(crate) failed: BTreeSet<String>,
    /// Manual test cases in document order.
    pub(crate) manual: Vec<ManualCase>,
    /// Milestones that must have no gap.
    pub(crate) finished: BTreeSet<String>,
    /// IDs whose checks cover only a part of the requirement.
    pub(crate) partly: BTreeSet<String>,
}

impl Docs {
    /// Reads and checks the four documents under `root`.
    ///
    /// Fails if one cannot be read or breaks a rule of its `read_` method.
    pub(crate) fn load(root: &Path) -> Result<Self, TraceError> {
        let mut docs = Self::default();
        let process = read(root, PROCESS)?;
        // Requirements first and records last: each refers to the ones before.
        docs.read_requirements(REQUIREMENTS, &read(root, REQUIREMENTS)?)?;
        docs.read_requirements(PROCESS, &process)?;
        docs.read_designs(ARCHITECTURE, &read(root, ARCHITECTURE)?)?;
        docs.read_designs(PROCESS, &process)?;
        let verification = read(root, VERIFICATION)?;
        docs.read_records(VERIFICATION, &verification)?;
        docs.read_records(PROCESS, &process)?;
        let lines = visible_lines(&verification);
        docs.read_finished(&lines)?;
        docs.read_partly(&lines)?;
        Ok(docs)
    }

    /// Fails at `file:line` unless `id` is a requirement or design ID.
    pub(crate) fn known(&self, id: &str, file: &Path, line: usize) -> Result<(), TraceError> {
        if self.requirements.contains_key(id) || self.designs.contains_key(id) {
            Ok(())
        } else {
            Err(TraceError::at(file, line, format!("unknown ID `{id}`")))
        }
    }

    /// Reads the `ID | Requirement | Milestone` rows of the document `name`.
    /// The process document holds them in one section, beside other tables.
    ///
    /// Fails on a row or anchor that cannot be parsed, a bad milestone, a
    /// duplicate ID or an ID of the other document.
    fn read_requirements(&mut self, name: &'static str, text: &str) -> Result<(), TraceError> {
        let lines = visible_lines(text);
        for row in checked_rows(&lines, Path::new(name))? {
            if name != PROCESS || row.section == PROCESS_REQUIREMENTS {
                self.read_requirement(name, &row)?;
            }
        }
        Ok(())
    }

    /// Reads one requirement row of the document `name`.
    ///
    /// Fails as listed for [`Self::read_requirements`].
    fn read_requirement(&mut self, name: &'static str, row: &TableRow) -> Result<(), TraceError> {
        let file = Path::new(name);
        let line = row.line;
        let id = strip_anchor(row.cells[0]);
        if !is_requirement_id(id) {
            return Err(TraceError::at(file, line, format!("bad ID `{id}`")));
        }
        check_home(id, name, line)?;
        check_anchor(row.cells[0], id, file, line)?;
        let &[_, title, milestone] = &row.cells[..] else {
            return Err(TraceError::at(file, line, "expected three columns"));
        };
        if milestone != "later" && !is_milestone(milestone) {
            let message = "milestone must be `M<digit>` or `later`";
            return Err(TraceError::at(file, line, message));
        }
        let requirement = Requirement {
            file: name,
            title: title.to_owned(),
            milestone: milestone.to_owned(),
        };
        if self
            .requirements
            .insert(id.to_owned(), requirement)
            .is_some()
        {
            return Err(TraceError::at(file, line, format!("duplicate ID `{id}`")));
        }
        Ok(())
    }

    /// Reads the `## DS-nn Title` or `## PS-nn Title` headings and their `Covers:` lines.
    ///
    /// Fails on a `DS-` or `PS-` heading of another level or form, a duplicate ID,
    /// an ID of the other document, or a missing or invalid `Covers:` line.
    ///
    /// `name` is the path of the document, relative to the repository root. It is
    /// kept in each [`Design`] and named in errors.
    fn read_designs(&mut self, name: &'static str, text: &str) -> Result<(), TraceError> {
        let file = Path::new(name);
        let mut lines = visible_lines(text).into_iter().peekable();
        while let Some((line, heading)) = lines.next() {
            let title = heading.trim_start_matches('#');
            let level = heading.len() - title.len();
            let title = title.trim_start();
            if level == 0 || !(title.starts_with("DS-") || title.starts_with("PS-")) {
                continue;
            }
            let id = title.split_whitespace().next().unwrap_or(title);
            if level != 2 || !is_design_id(id) {
                let message = "a design heading has the form `## DS-nn Title` or `## PS-nn Title`";
                return Err(TraceError::at(file, line, message));
            }
            check_home(id, name, line)?;
            let next = lines.find(|(_, l)| !l.trim().is_empty());
            let covers = self.read_covers(file, next.as_ref(), line)?;
            if let Some((number, _)) = lines.peek().filter(|l| wraps(next.as_ref(), l)) {
                return Err(TraceError::at(
                    file,
                    *number,
                    "an ID list must be on one line",
                ));
            }
            let design = Design {
                file: name,
                anchor: anchor(title),
                covers,
            };
            if self.designs.insert(id.to_owned(), design).is_some() {
                return Err(TraceError::at(file, line, format!("duplicate ID `{id}`")));
            }
        }
        Ok(())
    }

    /// Requirement IDs of the line that follows the heading at `heading`.
    ///
    /// Fails if it is not a `Covers:` list of known requirements.
    fn read_covers(
        &self,
        file: &Path,
        next: Option<&(usize, String)>,
        heading: usize,
    ) -> Result<Vec<String>, TraceError> {
        let Some((line, list)) = next.and_then(|(n, l)| Some((*n, l.strip_prefix("Covers:")?)))
        else {
            return Err(TraceError::at(file, heading, "no `Covers:` line"));
        };
        let Some(covers) = split_ids(list) else {
            return Err(TraceError::at(file, line, "empty entry in `Covers:`"));
        };
        match covers.iter().find(|c| !self.requirements.contains_key(*c)) {
            Some(id) => Err(TraceError::at(file, line, format!("unknown ID `{id}`"))),
            None => Ok(covers),
        }
    }

    /// Reads the evidence table and the manual test cases of the document
    /// `name`.
    ///
    /// Fails on a row or anchor that cannot be parsed or an `ID` table in
    /// another section.
    fn read_records(&mut self, name: &'static str, text: &str) -> Result<(), TraceError> {
        let file = Path::new(name);
        let lines = visible_lines(text);
        for row in checked_rows(&lines, file)? {
            match row.section {
                "Evidence" => self.read_evidence(name, &row)?,
                "Manual test cases" => self.read_manual(name, &row)?,
                PROCESS_REQUIREMENTS if name == PROCESS => {}
                _ => {
                    let message = "`ID` table outside the sections that may hold one";
                    return Err(TraceError::at(file, row.line, message));
                }
            }
        }
        Ok(())
    }

    /// Reads the single `Finished milestones:` line.
    ///
    /// Fails unless there is exactly one, listing `none` or known milestones.
    fn read_finished(&mut self, lines: &[(usize, String)]) -> Result<(), TraceError> {
        let file = Path::new(VERIFICATION);
        let found: Vec<(usize, &str)> = lines
            .iter()
            .filter_map(|(n, l)| Some((*n, l.trim().strip_prefix(FINISHED)?.trim())))
            .collect();
        let &[(line, list)] = &found[..] else {
            let message = format!("{VERIFICATION}: expected one `{FINISHED}` line");
            return Err(TraceError::new(message));
        };
        if lines
            .iter()
            .any(|(n, l)| *n == line + 1 && continues_milestones(l))
        {
            return Err(TraceError::at(
                file,
                line + 1,
                "milestones must be on one line",
            ));
        }
        if list == "none" {
            return Ok(());
        }
        let Some(milestones) = split_ids(list) else {
            return Err(TraceError::at(file, line, "empty milestone entry"));
        };
        for milestone in milestones {
            // A misspelled milestone would silently switch the gate off.
            let used = self.requirements.values().any(|r| r.milestone == milestone);
            if !is_milestone(&milestone) || !used {
                let message = format!("no requirement has milestone `{milestone}`");
                return Err(TraceError::at(file, line, message));
            }
            self.finished.insert(milestone);
        }
        Ok(())
    }

    /// Reads the `Partly verified:` lines, if any.
    ///
    /// Fails on an ID that no requirement has, a list on several lines, or the
    /// words in another form, which would otherwise be ignored.
    fn read_partly(&mut self, lines: &[(usize, String)]) -> Result<(), TraceError> {
        let file = Path::new(VERIFICATION);
        for (index, (line, text)) in lines.iter().enumerate() {
            let Some(list) = text.trim().strip_prefix(PARTLY) else {
                if text.to_lowercase().contains(&PARTLY.to_lowercase()) {
                    let message = format!("a line with `{PARTLY}` must start with it");
                    return Err(TraceError::at(file, *line, message));
                }
                continue;
            };
            let next = lines.get(index + 1);
            if next.is_some_and(|next| wraps(Some(&lines[index]), next)) {
                return Err(TraceError::at(file, line + 1, "IDs must be on one line"));
            }
            let Some(ids) = split_ids(list.trim()) else {
                return Err(TraceError::at(file, *line, "empty ID entry"));
            };
            for id in ids {
                // A misspelled ID would leave the requirement shown as verified.
                if !self.requirements.contains_key(&id) {
                    return Err(TraceError::at(file, *line, format!("unknown ID `{id}`")));
                }
                self.partly.insert(id);
            }
        }
        Ok(())
    }

    /// Reads one `ID | Evidence | Result` row.
    ///
    /// Fails on an unknown ID, a missing cell or a bad result.
    fn read_evidence(&mut self, name: &str, row: &TableRow) -> Result<(), TraceError> {
        let file = Path::new(name);
        let line = row.line;
        let &[first, evidence, result] = &row.cells[..] else {
            return Err(TraceError::at(file, line, "expected three columns"));
        };
        let id = strip_anchor(first);
        self.known(id, file, line)?;
        check_home(id, name, line)?;
        if evidence.is_empty() {
            return Err(TraceError::at(
                file,
                line,
                format!("`{id}` has no evidence"),
            ));
        }
        let passed = passed(result, file, line)?;
        *self.evidence.entry(id.to_owned()).or_insert(true) &= passed;
        if result == "fail" {
            self.failed.insert(id.to_owned());
        }
        Ok(())
    }

    /// Reads one `ID | Test case | Verifies | Result` row.
    ///
    /// Fails on a bad or duplicate ID, an empty or unknown `Verifies` entry or
    /// a bad result.
    fn read_manual(&mut self, name: &'static str, row: &TableRow) -> Result<(), TraceError> {
        let file = Path::new(name);
        let line = row.line;
        let &[first, _, verifies, result] = &row.cells[..] else {
            return Err(TraceError::at(file, line, "expected four columns"));
        };
        let id = strip_anchor(first);
        if !is_test_case_id(id) {
            return Err(TraceError::at(
                file,
                line,
                format!("bad test case ID `{id}`"),
            ));
        }
        check_home(id, name, line)?;
        check_anchor(first, id, file, line)?;
        if self.manual.iter().any(|case| case.id == id) {
            return Err(TraceError::at(file, line, format!("duplicate ID `{id}`")));
        }
        let Some(verifies) = split_ids(verifies) else {
            return Err(TraceError::at(file, line, "empty entry in `Verifies`"));
        };
        for target in &verifies {
            self.known(target, file, line)?;
        }
        check_side(id, &verifies, file, line)?;
        self.manual.push(ManualCase {
            file: name,
            id: id.to_owned(),
            verifies,
            passed: passed(result, file, line)?,
            line,
        });
        Ok(())
    }
}

/// Whether `line` directly follows `list` and continues it.
fn wraps(list: Option<&(usize, String)>, line: &(usize, String)) -> bool {
    list.is_some_and(|(n, _)| n + 1 == line.0) && continues_list(&line.1)
}

/// Whether `line` starts like the rest of a milestone list.
fn continues_milestones(line: &str) -> bool {
    let line = line.trim_start();
    let first = line.split(|c: char| c == ',' || c.is_whitespace()).next();
    line.starts_with(',') || first.is_some_and(is_milestone)
}

/// Whether a result cell is `pass`; fails unless it is a known result.
fn passed(result: &str, file: &Path, line: usize) -> Result<bool, TraceError> {
    if matches!(result, "pass" | "fail" | "not run") {
        Ok(result == "pass")
    } else {
        let message = "result must be `pass`, `fail` or `not run`";
        Err(TraceError::at(file, line, message))
    }
}

/// Reads a document; fails if it cannot, naming the file.
fn read(root: &Path, file: &str) -> Result<String, TraceError> {
    fs::read_to_string(root.join(file)).map_err(|e| TraceError::new(format!("{file}: {e}")))
}

/// Lines outside fenced code blocks and HTML comments, with line numbers.
///
/// Hidden lines are dropped, not blanked, so a comment does not end a table.
fn visible_lines(text: &str) -> Vec<(usize, String)> {
    let mut fence = Fence::default();
    let mut in_comment = false;
    let mut lines = Vec::new();
    for (number, line) in (1..).zip(text.lines()) {
        if !in_comment && fence.hides(line) {
            continue;
        }
        let was_in_comment = in_comment;
        let visible = strip_comments(line, &mut in_comment);
        // Keep real blank lines, which end a table, and drop lines that only a
        // comment made blank.
        if (!was_in_comment && visible == line) || !visible.trim().is_empty() {
            lines.push((number, visible));
        }
    }
    lines
}

/// `line` without HTML comments; `in_comment` carries over to the next line.
fn strip_comments(mut line: &str, in_comment: &mut bool) -> String {
    let mut visible = String::new();
    loop {
        let marker = if *in_comment { "-->" } else { "<!--" };
        let Some((before, after)) = line.split_once(marker) else {
            break;
        };
        if !*in_comment {
            visible.push_str(before);
        }
        *in_comment = !*in_comment;
        line = after;
    }
    if !*in_comment {
        visible.push_str(line);
    }
    visible
}

/// A data row of a table whose header starts with `ID`.
struct TableRow<'a> {
    /// 1-based line number.
    line: usize,
    /// Text of the enclosing `## ` heading.
    section: &'a str,
    /// Trimmed cells; never empty.
    cells: Vec<&'a str>,
}

/// What a table's header says about its rows.
#[derive(Clone, Copy)]
enum Table {
    /// Header starts with `ID`: every row is a definition or a record.
    Ids,
    /// Another header: rows may mention IDs.
    Other,
    /// First row starts with an ID, so the real header is missing.
    Headless,
}

impl Table {
    /// Kind of the table whose first row starts with `first`.
    fn of(first: &str) -> Self {
        if first == "ID" {
            Self::Ids
        } else if is_id_shaped(first) {
            Self::Headless
        } else {
            Self::Other
        }
    }
}

/// The table rows of a document.
#[derive(Default)]
struct Tables<'a> {
    /// Data rows of all `ID` tables.
    rows: Vec<TableRow<'a>>,
    /// Lines of other tables, which may mention IDs.
    other: BTreeSet<usize>,
}

/// Splits the table lines by the kind of their table.
fn tables(lines: &[(usize, String)]) -> Tables<'_> {
    let mut section = "";
    let mut table = None;
    let mut found = Tables::default();
    for (line, content) in lines {
        if let Some(heading) = content.strip_prefix("## ") {
            section = heading.trim();
        }
        let Some(cells) = cells(content) else {
            table = None;
            continue;
        };
        // The first row of a table decides how all of its rows are read.
        let is_header = table.is_none();
        match *table.get_or_insert_with(|| Table::of(cells[0])) {
            Table::Ids if !is_header && !is_separator(&cells) => found.rows.push(TableRow {
                line: *line,
                section,
                cells,
            }),
            Table::Other => {
                found.other.insert(*line);
            }
            Table::Ids | Table::Headless => {}
        }
    }
    found
}

/// The `ID` table rows; fails if a definition or record would be lost.
fn checked_rows<'a>(
    lines: &'a [(usize, String)],
    file: &Path,
) -> Result<Vec<TableRow<'a>>, TraceError> {
    let found = tables(lines);
    check_anchors_parsed(lines, &found.rows, file)?;
    check_no_dropped_rows(lines, &found, file)?;
    Ok(found.rows)
}

/// Whether a cell starts like an ID, even a malformed one.
fn is_id_shaped(cell: &str) -> bool {
    starts_with_id(&strip_anchor(cell).to_ascii_lowercase())
}

/// Fails on a line that looks like an ID row but is in no table that is read.
///
/// Markdown does not need the leading `|`, so such a row is shown as part of a
/// table although the parser does not see it.
fn check_no_dropped_rows(
    lines: &[(usize, String)],
    found: &Tables,
    file: &Path,
) -> Result<(), TraceError> {
    let parsed: BTreeSet<usize> = found.rows.iter().map(|row| row.line).collect();
    let dropped = lines.iter().find(|(number, line)| {
        let first = line.trim().trim_start_matches('|').split_once('|');
        first.is_some_and(|(cell, _)| is_id_shaped(cell.trim()))
            && !parsed.contains(number)
            && !found.other.contains(number)
    });
    match dropped {
        Some((line, _)) => {
            let message = "row is not read; it needs a leading `|` in an `ID` table";
            Err(TraceError::at(file, *line, message))
        }
        None => Ok(()),
    }
}

/// Fails on an anchor line that is not a parsed row, so no definition is lost.
fn check_anchors_parsed(
    lines: &[(usize, String)],
    rows: &[TableRow],
    file: &Path,
) -> Result<(), TraceError> {
    let parsed: BTreeSet<usize> = rows.iter().map(|row| row.line).collect();
    match lines
        .iter()
        .find(|(n, l)| l.contains("<a id=") && !parsed.contains(n))
    {
        Some((line, _)) => {
            let message = "anchor is not in a row of an `ID` table";
            Err(TraceError::at(file, *line, message))
        }
        None => Ok(()),
    }
}

/// Cells of a table line, trimmed; `None` for any other line.
///
/// As in GitHub Markdown, `\|` is text and does not end a cell.
fn cells(line: &str) -> Option<Vec<&str>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut cells = Vec::new();
    let (mut start, mut escaped) = (0, false);
    for (at, c) in inner.char_indices() {
        if c == '|' && !escaped {
            cells.push(inner[start..at].trim());
            start = at + 1;
        }
        escaped = c == '\\' && !escaped;
    }
    cells.push(inner[start..].trim());
    Some(cells)
}

/// Whether a row is the `|---|` line under a table header.
fn is_separator(cells: &[&str]) -> bool {
    cells
        .iter()
        .all(|c| c.chars().all(|c| matches!(c, '-' | ':' | ' ')))
}

/// ID of a cell such as `<a id="f-01"></a>F-01`.
fn strip_anchor(cell: &str) -> &str {
    cell.split_once("</a>").map_or(cell, |(_, id)| id.trim())
}

/// Fails unless the cell defines the anchor that matrix links point to.
fn check_anchor(cell: &str, id: &str, file: &Path, line: usize) -> Result<(), TraceError> {
    let anchor = format!("<a id=\"{}\"></a>", id.to_ascii_lowercase());
    if cell.starts_with(&anchor) {
        Ok(())
    } else {
        Err(TraceError::at(
            file,
            line,
            format!("`{id}` needs `{anchor}`"),
        ))
    }
}

/// Whether `id` has the form `X-nn` with a requirement prefix.
fn is_requirement_id(id: &str) -> bool {
    id.split_once('-').is_some_and(|(prefix, number)| {
        REQUIREMENT_PREFIXES.iter().any(|p| prefix.chars().eq([*p])) && is_digits(number, ID_DIGITS)
    })
}

/// Fails unless `id` is defined in the document it belongs to: process IDs in
/// the process document, all others outside it.
fn check_home(id: &str, name: &str, line: usize) -> Result<(), TraceError> {
    if id.starts_with(PROCESS_PREFIX) == (name == PROCESS) {
        return Ok(());
    }
    let message = format!("`{id}` belongs in another document; `P` IDs are in {PROCESS}");
    Err(TraceError::at(Path::new(name), line, message))
}

/// Fails unless the test case `case` verifies only IDs of its own side: a `PT`
/// case only process IDs, a `TC` case none of them.
pub(crate) fn check_side(
    case: &str,
    verifies: &[String],
    file: &Path,
    line: usize,
) -> Result<(), TraceError> {
    let process = case.starts_with(PROCESS_PREFIX);
    match verifies
        .iter()
        .find(|id| id.starts_with(PROCESS_PREFIX) != process)
    {
        Some(id) => {
            let message = format!("`{case}` cannot verify `{id}`: one is of the process");
            Err(TraceError::at(file, line, message))
        }
        None => Ok(()),
    }
}

/// Whether `id` has the form `DS-nn` or `PS-nn`.
fn is_design_id(id: &str) -> bool {
    id.strip_prefix("DS-")
        .or_else(|| id.strip_prefix("PS-"))
        .is_some_and(|n| is_digits(n, ID_DIGITS))
}

/// Whether `text` has the form `M<digit>`.
fn is_milestone(text: &str) -> bool {
    matches!(text.as_bytes(), [b'M', digit] if digit.is_ascii_digit())
}

/// Anchor GitHub gives a heading: lowercase, punctuation removed, spaces to `-`.
fn anchor(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .map(|c| {
            if c == ' ' {
                '-'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}
