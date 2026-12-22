//! Fuzzy matching, and searching a whole folder tree as you type.

use crate::listing::Entry;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

/// Only this many of the best matches are shown.
const SHOWN: usize = 2000;
/// Stops one search from using up the memory. Roughly 200 MB.
const MOST: usize = 1_500_000;

/// How well every word of `query` fits `path`, or `None` if one doesn't. A word starting with a
/// dot means a file extension. Matches in the last part of the path beat matches in its folders.
pub fn score(query: &str, path: &str) -> Option<i32> {
    let path = path.to_lowercase();
    let name_at = path.rfind('/').map_or(0, |i| i + 1);
    let mut total = -(path.len().min(200) as i32) / 4;
    for word in query.split_whitespace() {
        total += if word.len() > 1 && word.starts_with('.') && path[name_at..].ends_with(&word.to_lowercase()) {
            500
        } else {
            word_score(&word.to_lowercase(), &path[name_at..]).or_else(|| word_score(word.to_lowercase().as_str(), &path).map(|s| s / 4))?
        };
    }
    Some(total)
}

fn word_score(word: &str, text: &str) -> Option<i32> {
    if text == word {
        return Some(1000);
    }
    if let Some(i) = text.find(word) {
        let starts_word = i == 0 || !text[..i].ends_with(char::is_alphanumeric);
        return Some(if i == 0 {
            850
        } else if starts_word {
            750
        } else {
            600
        });
    }
    // The letters in order, with gaps. The fewer and shorter the gaps, the better.
    let mut letters = word.chars().peekable();
    let (mut gaps, mut runs, mut inside, mut started) = (0, 0, false, false);
    for c in text.chars() {
        if letters.next_if_eq(&c).is_some() {
            runs += i32::from(!inside);
            inside = true;
            started = true;
        } else {
            inside = false;
            gaps += i32::from(started && letters.peek().is_some());
        }
    }
    letters.peek().is_none().then(|| (450 - gaps * 8 - runs * 30).max(10))
}

#[derive(Default)]
pub struct Results {
    pub query: String,
    pub entries: Vec<Entry>,
    pub matched: usize,
    pub seen: usize,
    pub done: bool,
    pub full: bool,
}

struct Shared {
    stop: AtomicBool,
    queue_open: AtomicUsize,
    count: AtomicUsize,
    /// Stops at this many.
    most: usize,
    found: Mutex<Vec<Found>>,
    query: Mutex<String>,
    /// Signalled when the query changes or the search is dropped.
    changed: Condvar,
}

struct Found {
    rel: PathBuf,
    text: String,
}

pub struct Search {
    shared: Arc<Shared>,
    results: mpsc::Receiver<Results>,
}

impl Search {
    pub fn start(dir: PathBuf, query: String, hidden: bool, wake: impl Fn() + Send + 'static) -> Search {
        Search::up_to(MOST, dir, query, hidden, wake)
    }

    fn up_to(most: usize, dir: PathBuf, query: String, hidden: bool, wake: impl Fn() + Send + 'static) -> Search {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            queue_open: AtomicUsize::new(1),
            count: AtomicUsize::new(0),
            most,
            found: Mutex::default(),
            query: Mutex::new(query),
            changed: Condvar::new(),
        });
        let (tx, results) = mpsc::channel();
        let s = shared.clone();
        std::thread::spawn(move || {
            let (s2, d2) = (s.clone(), dir.clone());
            std::thread::spawn(move || walk_all(&d2, &s2, hidden));
            collect(&dir, &s, &tx, wake);
        });
        Search { shared, results }
    }

    pub fn set_query(&self, q: &str) {
        q.clone_into(&mut self.shared.query.lock().unwrap());
        self.shared.changed.notify_all();
    }

    /// The newest results, if there are new ones.
    pub fn poll(&self) -> Option<Results> {
        self.results.try_iter().last()
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        // Under the lock, so the collector can't miss it just before it starts waiting.
        let _query = self.shared.query.lock().unwrap();
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changed.notify_all();
    }
}

fn walk_all(root: &Path, s: &Shared, hidden: bool) {
    // Its own threads, so waiting for a slow drive doesn't hold up sorting and matching.
    if let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(8).build() {
        pool.scope(|scope| walk(scope, root, PathBuf::new(), s, hidden));
    }
    s.queue_open.store(0, Ordering::Release);
}

fn walk<'a>(scope: &rayon::Scope<'a>, root: &'a Path, rel: PathBuf, s: &'a Shared, hidden: bool) {
    let Ok(dir) = std::fs::read_dir(root.join(&rel)) else { return };
    let mut batch = vec![];
    for e in dir.flatten() {
        if s.stop.load(Ordering::Relaxed) {
            return;
        }
        if s.count.load(Ordering::Relaxed) >= s.most {
            break;
        }
        let name = e.file_name();
        if !hidden && name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = rel.join(&name);
        // Links aren't followed, so loops are impossible. The kernel's own virtual files are skipped.
        if e.file_type().is_ok_and(|t| t.is_dir()) && !is_virtual(&root.join(&path)) {
            let next = path.clone();
            scope.spawn(move |scope| walk(scope, root, next, s, hidden));
        }
        s.count.fetch_add(1, Ordering::Relaxed);
        batch.push(Found { text: crate::listing::display(&path), rel: path });
    }
    s.found.lock().unwrap().append(&mut batch);
}

fn is_virtual(p: &Path) -> bool {
    ["/proc", "/sys", "/dev", "/run/user"].iter().any(|v| p == Path::new(v))
}

fn collect(dir: &Path, s: &Shared, tx: &mpsc::Sender<Results>, wake: impl Fn()) {
    let mut all: Vec<Found> = vec![];
    let (mut query, mut finished, mut first) = (String::new(), false, true);
    while !s.stop.load(Ordering::Relaxed) {
        let done = s.queue_open.load(Ordering::Acquire) == 0;
        let before = all.len();
        all.append(&mut s.found.lock().unwrap());
        let now = s.query.lock().unwrap().clone();
        if first || now != query || all.len() != before || done != finished {
            (query, finished, first) = (now, done, false);
            let mut hits: Vec<(i32, usize)> = all.par_iter().enumerate().filter_map(|(i, f)| Some((score(&query, &f.text)?, i))).collect();
            let matched = hits.len();
            let best = |a: &(i32, usize), b: &(i32, usize)| b.0.cmp(&a.0).then_with(|| all[a.1].text.cmp(&all[b.1].text));
            if matched > SHOWN {
                hits.select_nth_unstable_by(SHOWN, best);
                hits.truncate(SHOWN);
            }
            hits.sort_unstable_by(best);
            let entries = hits.par_iter().map(|&(_, i)| Entry::read(dir, all[i].rel.clone())).collect();
            if tx.send(Results { query: query.clone(), entries, matched, seen: all.len(), done, full: all.len() >= s.most }).is_err() {
                return;
            }
            wake();
        }
        if finished {
            // Nothing more to find, so sleep until the query changes.
            let asked = s.query.lock().unwrap();
            drop(s.changed.wait_while(asked, |q| *q == query && !s.stop.load(Ordering::Relaxed)).unwrap());
        } else {
            // Not too often while files are still pouring in, since each round looks at all of them.
            std::thread::sleep(Duration::from_millis(120));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(q: &str, v: &[&'a str]) -> Vec<&'a str> {
        let mut h: Vec<_> = v.iter().filter_map(|p| Some((score(q, p)?, *p))).collect();
        h.sort_by_key(|(s, _)| -s);
        h.into_iter().map(|(_, p)| p).collect()
    }

    #[test]
    fn better_matches_come_first() {
        assert_eq!(best("main", &["domain.txt", "src/main.rs", "main/other.rs", "x.rs"]), ["src/main.rs", "domain.txt", "main/other.rs"]);
        assert_eq!(best("rdm", &["README.md", "notes.txt"]), ["README.md"]);
    }

    #[test]
    fn every_word_must_fit_and_dot_means_extension() {
        assert_eq!(best("holiday .jpg", &["pics/Holiday 1.JPG", "pics/holiday.txt", "jpg/a"]), ["pics/Holiday 1.JPG"]);
        assert!(score("", "anything").is_some());
        assert!(score("É", "café").is_some());
    }

    #[test]
    fn searches_a_tree() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("a/b")).unwrap();
        std::fs::write(t.path().join("a/b/target.txt"), "x").unwrap();
        std::fs::write(t.path().join("a/.secret-target"), "x").unwrap();
        std::os::unix::fs::symlink("..", t.path().join("a/loop")).unwrap();
        let run = |hidden| {
            let s = Search::start(t.path().into(), "target".into(), hidden, || {});
            loop {
                let r = s.results.recv_timeout(Duration::from_secs(10)).unwrap();
                if r.done {
                    return r.entries.into_iter().map(|e| e.text).collect::<Vec<_>>();
                }
            }
        };
        assert_eq!(run(false), ["a/b/target.txt"]);
        assert_eq!(run(true).len(), 2);
    }

    #[test]
    fn says_when_it_stopped_at_the_limit() {
        let t = tempfile::tempdir().unwrap();
        (0..20).for_each(|i| std::fs::write(t.path().join(format!("f{i}")), "").unwrap());
        let last = |most| {
            let s = Search::up_to(most, t.path().into(), "f".into(), false, || {});
            loop {
                let r = s.results.recv_timeout(Duration::from_secs(10)).unwrap();
                if r.done {
                    return (r.seen, r.full);
                }
            }
        };
        assert_eq!([last(5), last(100)], [(5, true), (20, false)]);
    }
}
