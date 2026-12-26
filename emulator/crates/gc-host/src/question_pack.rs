//! Question packs: new questions for the quiz cartridges, written as a text
//! file and built into a patch (see [`crate::softpatch`]).
//!
//! The text file is the same for every game; the module for each game
//! ([`quiz_wiz`]) knows its categories, characters and storage.
//!
//! ```text
//! ; A comment.
//! [Sports]
//! Q: Which country won the 2022 men's World Cup?
//! A: France
//! B: Brazil
//! C: Argentina
//! D: Croatia
//! Answer: C
//! ```
//!
//! Each question is a `Q:` line, four answers and an `Answer:` line, in that
//! order. Blank lines are ignored. Line breaks on the console's screen are
//! worked out by the build, so each entry is one line here.

use std::fmt::Write as _;
use std::path::Path;

pub mod quiz_wiz;

/// Largest text file read; 4,000 questions take about 700 KB.
pub const MAX_FILE: u64 = 8 << 20;

/// Problems listed before the rest are only counted.
const MAX_LISTED: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub answers: [String; 4],
    /// Index of the right answer in `answers`, 0 to 3.
    pub correct: usize,
    /// Line of the `Q:` entry in the file, for messages.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub questions: Vec<Question>,
    /// Line of the heading in the file, for messages.
    pub line: usize,
}

/// Problems found in a pack, each with its line, so that an author can fix
/// them all at once.
#[derive(Debug, Default)]
struct Problems(Vec<String>);

impl Problems {
    fn add(&mut self, line: usize, message: impl std::fmt::Display) {
        self.0.push(format!("line {line}: {message}"));
    }

    fn into_result<T>(self, value: T) -> Result<T, String> {
        if self.0.is_empty() {
            return Ok(value);
        }
        let mut text = self.0[..self.0.len().min(MAX_LISTED)].join("\n");
        if self.0.len() > MAX_LISTED {
            let _ = write!(text, "\n... and {} more", self.0.len() - MAX_LISTED);
        }
        Err(text)
    }
}

/// Reads and parses a question file.
pub fn load_file(path: &Path) -> Result<Vec<Category>, String> {
    let text = gc_core::file::read_text_capped(path, MAX_FILE)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}:\n{e}", path.display()))
}

/// The entries of a question, in the order they are written.
const KEYS: [&str; 6] = ["Q", "A", "B", "C", "D", "Answer"];

/// Parses a question file. The error lists every problem, one per line.
pub fn parse(text: &str) -> Result<Vec<Category>, String> {
    let mut problems = Problems::default();
    let mut categories: Vec<Category> = Vec::new();
    // The entries of the question being read, and the line it started on.
    let mut entries: Vec<String> = Vec::new();
    let mut start = 0;
    // After a misplaced entry, the rest of its question is passed over
    // rather than reported too.
    let mut skipping = false;
    for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let (line, raw) = (index + 1, raw.trim());
        if raw.is_empty() || raw.starts_with(';') {
            continue;
        }
        if let Some(name) = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            unfinished(&mut entries, start, &mut problems);
            let name = name.trim().to_owned();
            categories.push(Category { name, questions: Vec::new(), line });
            continue;
        }
        let Some((key, value)) = raw.split_once(':').and_then(|(key, value)| {
            let key = KEYS.iter().position(|k| k.eq_ignore_ascii_case(key.trim()))?;
            Some((key, value.trim()))
        }) else {
            problems.add(line, "expected [Category], Q:, A:, B:, C:, D: or Answer:");
            continue;
        };
        if key == 0 {
            unfinished(&mut entries, start, &mut problems);
            start = line;
            skipping = false;
        } else if key != entries.len() {
            if !skipping {
                problems.add(line, format!("expected {}: here, not {}:", KEYS[entries.len()], KEYS[key]));
            }
            entries.clear();
            skipping = true;
            continue;
        }
        if value.is_empty() {
            problems.add(line, format!("{}: is empty", KEYS[key]));
        }
        entries.push(value.to_owned());
        if entries.len() == KEYS.len() {
            finish(&mut entries, start, line, &mut categories, &mut problems);
        }
    }
    unfinished(&mut entries, start, &mut problems);
    problems.into_result(categories)
}

/// Reports a question that ends before its `Answer:` line.
fn unfinished(entries: &mut Vec<String>, start: usize, problems: &mut Problems) {
    if !entries.is_empty() {
        problems.add(start, format!("question has no {}: line", KEYS[entries.len()]));
        entries.clear();
    }
}

/// Adds the complete question in `entries` to the last category.
fn finish(
    entries: &mut Vec<String>,
    start: usize,
    line: usize,
    categories: &mut [Category],
    problems: &mut Problems,
) {
    let mut fields = std::mem::take(entries).into_iter();
    let mut next = || fields.next().unwrap_or_default();
    let text = next();
    let answers = [next(), next(), next(), next()];
    let letter = next();
    let Some(correct) = ["A", "B", "C", "D"].iter().position(|l| l.eq_ignore_ascii_case(&letter)) else {
        problems.add(line, format!("Answer: must be A, B, C or D, not \"{letter}\""));
        return;
    };
    match categories.last_mut() {
        Some(category) => category.questions.push(Question { text, answers, correct, line: start }),
        None => problems.add(start, "question before the first [Category]"),
    }
}

/// Writes categories in the form [`parse`] reads.
pub fn to_text(categories: &[Category]) -> String {
    let mut out = String::new();
    for category in categories {
        let _ = writeln!(out, "[{}]\n", category.name);
        for q in &category.questions {
            let _ = writeln!(out, "Q: {}", q.text);
            for (letter, answer) in ["A", "B", "C", "D"].iter().zip(&q.answers) {
                let _ = writeln!(out, "{letter}: {answer}");
            }
            let _ = writeln!(out, "Answer: {}\n", ["A", "B", "C", "D"][q.correct]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "; note\n[Sports]\nQ: One: two?\nA: a\nb: b\nC: c\nD: d\nAnswer: c\n";

    #[test]
    fn parses_and_writes_the_same_questions() {
        let pack = parse(GOOD).unwrap();
        assert_eq!(pack[0].name, "Sports");
        let q = &pack[0].questions[0];
        assert_eq!((q.text.as_str(), q.correct, q.line), ("One: two?", 2, 3));
        assert_eq!(q.answers, ["a", "b", "c", "d"]);
        let again = parse(&to_text(&pack)).unwrap();
        assert_eq!(again[0].questions[0].answers, q.answers);
        // A Windows file with a byte-order mark.
        let windows = format!("\u{feff}{}", GOOD.replace('\n', "\r\n"));
        assert_eq!(parse(&windows).unwrap(), pack);
    }

    #[test]
    fn reports_every_problem_with_its_line() {
        let text = "Q: early?\nA: a\nB: b\nC: c\nD: d\nAnswer: A\n\
                    [X]\nQ: skips B?\nA: a\nC: c\nD: d\nAnswer: A\n\
                    Q: bad letter?\nA: a\nB: b\nC: c\nD: d\nAnswer: E\nnonsense\n\
                    Q: fine?\nA: a\nB: b\nC: c\nD: d\nAnswer: D\nD: stray\n\
                    Q: cut short?\nA:\n";
        let error = parse(text).unwrap_err();
        let lines: Vec<&str> = error.lines().collect();
        assert_eq!(
            lines,
            [
                "line 1: question before the first [Category]",
                "line 10: expected B: here, not C:",
                "line 18: Answer: must be A, B, C or D, not \"E\"",
                "line 19: expected [Category], Q:, A:, B:, C:, D: or Answer:",
                "line 26: expected Q: here, not D:",
                "line 28: A: is empty",
                "line 27: question has no B: line",
            ]
        );
    }

    #[test]
    fn a_file_cut_anywhere_never_panics() {
        for end in 0..=GOOD.len() {
            let _ = parse(&GOOD[..end]);
        }
        let many = "junk\n".repeat(50);
        assert!(parse(&many).unwrap_err().ends_with("... and 30 more"));
    }
}
