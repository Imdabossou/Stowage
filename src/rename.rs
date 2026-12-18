//! Working out new names for many files at once.

use md5::{Digest, Md5};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
    Title,
}

pub struct Rule {
    /// Text with `{name}`, `{n}` and so on in it.
    pub pattern: String,
    pub find: String,
    pub replace: String,
    pub case: Case,
    pub start: u64,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { pattern: "{name}".into(), find: String::new(), replace: String::new(), case: Case::Keep, start: 1 }
    }
}

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: i64,
}

impl Item {
    pub fn old(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

impl Rule {
    /// The new name of each item.
    pub fn names(&self, items: &[Item]) -> Vec<OsString> {
        items.iter().enumerate().map(|(i, item)| self.name(item, self.start.saturating_add(i as u64))).collect()
    }

    fn name(&self, item: &Item, n: u64) -> OsString {
        let old = item.old();
        let (stem, ext) = match old.rfind('.').filter(|&i| i > 0 && !item.is_dir) {
            Some(i) => (&old[..i], &old[i + 1..]),
            None => (&old[..], ""),
        };
        let stem = if self.find.is_empty() { stem.to_string() } else { stem.replace(&self.find, &self.replace) };
        let date = chrono::DateTime::from_timestamp(item.modified, 0).map(|t| t.with_timezone(&chrono::Local));
        let date = |f: &str| date.map(|d| d.format(f).to_string()).unwrap_or_default();
        let (mut out, mut rest, mut own_ext) = (String::new(), &*self.pattern, false);
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let Some((word, after)) = after.split_once('}') else {
                out.push('{');
                rest = after;
                continue;
            };
            match word {
                "name" => out.push_str(&stem),
                "ext" => {
                    own_ext = true;
                    out.push_str(ext);
                }
                "n" => out.push_str(&n.to_string()),
                "date" => out.push_str(&date("%Y-%m-%d")),
                "time" => out.push_str(&date("%H-%M-%S")),
                "id" => {
                    let sum = Md5::digest(item.path.as_os_str().as_encoded_bytes());
                    out.extend(sum[..4].iter().map(|b| format!("{b:02x}")));
                }
                _ => match word.strip_prefix("n:").and_then(|w| w.parse::<usize>().ok()).filter(|w| *w <= 20) {
                    Some(width) => out.push_str(&format!("{n:0width$}")),
                    None => {
                        out.push('{');
                        out.push_str(word);
                        out.push('}');
                    }
                },
            }
            rest = after;
        }
        out.push_str(rest);
        out = match self.case {
            Case::Keep => out,
            Case::Lower => out.to_lowercase(),
            Case::Upper => out.to_uppercase(),
            Case::Title => title(&out),
        };
        if !own_ext && !ext.is_empty() {
            out.push('.');
            out.push_str(ext);
        }
        // Compared as shown, so a name with unreadable bytes isn't changed by accident.
        if out == old { item.path.file_name().unwrap_or_default().into() } else { out.into() }
    }
}

fn title(s: &str) -> String {
    let mut start = true;
    let mut out = String::new();
    for c in s.chars() {
        if start {
            out.extend(c.to_uppercase())
        } else {
            out.extend(c.to_lowercase())
        }
        start = !c.is_alphanumeric() && c != '\'';
    }
    out
}

/// What's wrong with each new name. Looks at the drive, so only call it when the names change.
pub fn problems(items: &[(PathBuf, OsString)]) -> Vec<Option<&'static str>> {
    let targets: Vec<PathBuf> = items.iter().map(|(p, n)| p.with_file_name(n)).collect();
    let mut times: HashMap<&Path, usize> = HashMap::new();
    for t in &targets {
        *times.entry(t).or_default() += 1;
    }
    let sources: HashSet<&Path> = items.iter().map(|(p, _)| p.as_path()).collect();
    items
        .iter()
        .zip(&targets)
        .map(|((from, name), to)| {
            if crate::ops::check_name(name).is_err() {
                Some("can't be used")
            } else if times[to.as_path()] > 1 {
                Some("is used twice")
            } else if name.len() > 255 {
                Some("is too long")
            } else if from != to && !sources.contains(to.as_path()) && std::fs::symlink_metadata(to).is_ok() && !crate::ops::same_file(from, to) {
                Some("already exists")
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(rule: Rule, names: &[&str]) -> Vec<String> {
        let items: Vec<Item> = names.iter().map(|n| Item { path: Path::new("/nowhere").join(n), is_dir: n.contains("dir"), modified: 0 }).collect();
        rule.names(&items).into_iter().map(|n| n.into_string().unwrap()).collect()
    }

    #[test]
    fn fills_in_patterns() {
        let r = |p: &str| Rule { pattern: p.into(), ..Rule::default() };
        assert_eq!(run(r("{name}"), &["a.txt", "dir.d", ".rc"]), ["a.txt", "dir.d", ".rc"]);
        assert_eq!(run(Rule { start: 9, ..r("Trip {n:3}") }, &["a.JPG", "b"]), ["Trip 009.JPG", "Trip 010"]);
        assert_eq!(run(r("{ext}-{name}{x}{"), &["a.txt"]), ["txt-a{x}{"]);
        assert_eq!(run(r("{id}"), &["a"])[0].len(), 8);
    }

    #[test]
    fn replaces_and_changes_case() {
        let r = Rule { find: "_".into(), replace: " ".into(), case: Case::Title, ..Rule::default() };
        assert_eq!(run(r, &["my_holiday_don't.txt"]), ["My Holiday Don't.txt"]);
    }

    #[test]
    fn finds_problems() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("c"), "").unwrap();
        let p = |a: &str, b: &str| (t.path().join(a), OsString::from(b));
        assert_eq!(problems(&[p("a", "b"), p("b", "a")]), [None, None]);
        assert_eq!(problems(&[p("a", &"x".repeat(256))]), [Some("is too long")]);
        assert_eq!(
            problems(&[p("a", "x"), p("b", "x"), p("d", "c"), p("e", "a/b")]),
            [Some("is used twice"), Some("is used twice"), Some("already exists"), Some("can't be used")]
        );
    }
}
