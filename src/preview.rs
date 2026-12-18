//! What the preview panel shows about one file or folder, read in the background.

use crate::listing::{self, Entry, fmt_size, fmt_time};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const TEXT: usize = 256 << 10;

pub enum Body {
    /// Drawn from its thumbnail.
    Picture,
    Text(Vec<String>, bool),
    Folder(Vec<Entry>),
    Nothing,
}

enum Part {
    Start(Body, Vec<(&'static str, String)>),
    Sum(usize, u64, bool),
}

pub struct Preview {
    pub path: PathBuf,
    pub modified: i64,
    pub body: Option<Body>,
    pub details: Vec<(&'static str, String)>,
    /// Files, bytes, and whether that's all of them.
    pub sum: Option<(usize, u64, bool)>,
    parts: mpsc::Receiver<Part>,
    stop: Arc<AtomicBool>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Preview {
    pub fn start(path: PathBuf, modified: i64, kind: String, hidden: bool, wake: impl Fn() + Send + 'static) -> Preview {
        let (tx, parts) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (p, s) = (path.clone(), stop.clone());
        std::thread::spawn(move || {
            let (body, details) = read(&p, &kind, hidden, &s);
            let folder = p.is_dir();
            if tx.send(Part::Start(body, details)).is_err() {
                return;
            }
            wake();
            if folder {
                let mut last = Instant::now();
                let (mut files, mut bytes) = (0, 0);
                add_up(&p, &s, &mut |size| {
                    files += 1;
                    bytes += size;
                    if last.elapsed() > Duration::from_millis(250) {
                        last = Instant::now();
                        let _ = tx.send(Part::Sum(files, bytes, false));
                        wake();
                    }
                });
                let _ = tx.send(Part::Sum(files, bytes, true));
                wake();
            }
        });
        Preview { path, modified, body: None, details: vec![], sum: None, parts, stop }
    }

    pub fn poll(&mut self) {
        for p in self.parts.try_iter() {
            match p {
                Part::Start(b, d) => (self.body, self.details) = (Some(b), d),
                Part::Sum(f, b, done) => self.sum = Some((f, b, done)),
            }
        }
    }
}

/// Calls `each` with the size of every file below `dir`. Stays on one drive and doesn't follow links.
pub fn add_up(dir: &Path, stop: &AtomicBool, each: &mut dyn FnMut(u64)) {
    let Ok(dev) = fs::symlink_metadata(dir).map(|m| m.dev()) else { return };
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.is_dir() {
                each(if m.is_file() { m.len() } else { 0 });
            } else if m.dev() == dev {
                todo.push(e.path());
            }
        }
    }
}

fn read(path: &Path, kind: &str, hidden: bool, stop: &AtomicBool) -> (Body, Vec<(&'static str, String)>) {
    let details = details(path, kind);
    let Ok(m) = fs::metadata(path) else { return (Body::Nothing, details) };
    if m.is_dir() {
        let mut v: Vec<Entry> = fs::read_dir(path).into_iter().flatten().flatten().map(|e| Entry::read(path, e.file_name().into())).collect();
        v.retain(|e| hidden || !e.hidden());
        listing::sort(&mut v, listing::Sort::default());
        v.truncate(500);
        return (Body::Folder(v), details);
    }
    // Reading a pipe or device could wait forever or have an effect.
    if !m.is_file() {
        return (Body::Nothing, details);
    }
    if crate::thumbs::possible(kind) {
        return (Body::Picture, details);
    }
    // Only a ZIP has a list of its contents. Others have to be read from start to end.
    let quick = crate::archive::is_zip(path) || m.len() < 50 << 20;
    if quick && crate::archive::stem(&path.to_string_lossy()).is_some() {
        let list = crate::archive::list(path, stop).unwrap_or_default();
        let files = list.iter().filter(|i| !i.is_dir);
        let n = files.clone().count();
        let sum = format!("{n} file{}, {}", if n == 1 { "" } else { "s" }, fmt_size(files.map(|i| i.size).sum()));
        let mut details = details;
        details.insert(0, ("Contains", sum));
        let show =
            |i: crate::archive::Item| Entry { text: listing::display(&i.path), is_dir: i.is_dir, size: i.size, rel: i.path, ..Default::default() };
        return (Body::Folder(list.into_iter().take(500).map(show).collect()), details);
    }
    let mut b = vec![];
    if fs::File::open(path).and_then(|f| f.take(TEXT as u64).read_to_end(&mut b)).is_err() {
        return (Body::Nothing, details);
    }
    (text(b, m.len() > TEXT as u64), details)
}

fn text(mut b: Vec<u8>, cut: bool) -> Body {
    if b.is_empty() || b.contains(&0) {
        return Body::Nothing;
    }
    // The last character may have been cut in half.
    if let Err(e) = std::str::from_utf8(&b) {
        if e.error_len().is_none() {
            b.truncate(e.valid_up_to());
        } else if b.iter().filter(|b| **b < 32 && !b"\t\n\r\x0c\x1b".contains(b)).count() * 50 > b.len() {
            return Body::Nothing;
        }
    }
    let lines = String::from_utf8_lossy(&b)
        .lines()
        .map(|l| {
            let mut l = l.replace('\t', "    ");
            if let Some((i, _)) = l.char_indices().nth(1000) {
                l.truncate(i);
                l.push('…');
            }
            l
        })
        .collect();
    Body::Text(lines, cut)
}

fn details(path: &Path, kind: &str) -> Vec<(&'static str, String)> {
    let mut v = vec![];
    let Ok(m) = fs::symlink_metadata(path) else { return vec![("Problem", "This can't be read".into())] };
    if m.is_symlink() {
        v.push(("Links to", fs::read_link(path).map(|t| listing::display(&t)).unwrap_or_default()));
    }
    let m = fs::metadata(path).unwrap_or(m);
    if !m.is_dir() {
        v.push(("Kind", kind.into()));
        v.push(("Size", format!("{} ({} bytes)", fmt_size(m.len()), m.len())));
    }
    let time = |t: std::io::Result<std::time::SystemTime>| {
        t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| fmt_time(d.as_secs() as i64))
    };
    for (name, t) in [("Created", m.created()), ("Changed", m.modified()), ("Opened", m.accessed())] {
        v.extend(time(t).map(|t| (name, t)));
    }
    if kind.starts_with("image/")
        && let Ok((w, h)) = image::image_dimensions(path)
    {
        v.push(("Dimensions", format!("{w} \u{d7} {h}")));
    }
    v.push(("Owner", names("/etc/passwd", m.uid()) + ", group " + &names("/etc/group", m.gid())));
    v.push(("Permissions", mode(m.permissions().mode())));
    v
}

fn names(file: &str, id: u32) -> String {
    let all: HashMap<u32, String> = fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut p = l.split(':');
            let name = p.next()?;
            Some((p.nth(1)?.parse().ok()?, name.to_string()))
        })
        .collect();
    all.get(&id).cloned().unwrap_or_else(|| id.to_string())
}

fn mode(m: u32) -> String {
    let bits: String = (0..9).rev().map(|i| if m >> i & 1 == 1 { ['x', 'w', 'r'][i % 3] } else { '-' }).collect();
    format!("{bits} ({:o})", m & 0o7777)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_text_from_other_files() {
        let lines = |b: &[u8]| match text(b.to_vec(), false) {
            Body::Text(l, _) => Some(l),
            _ => None,
        };
        assert_eq!(lines(b"a\tb\r\nc"), Some(vec!["a    b".into(), "c".into()]));
        assert_eq!(lines("caf\u{e9}".as_bytes().split_last().unwrap().1), Some(vec!["caf".into()]));
        assert_eq!(lines(b"caf\xe9 au lait"), Some(vec!["caf\u{fffd} au lait".into()]));
        assert_eq!((lines(b"PNG\0\x01"), lines(b"\x01\x02\xff\x03")), (None, None));
        assert_eq!(mode(0o100754), "rwxr-xr-- (754)");
    }

    #[test]
    fn adds_up_a_folder() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("d")).unwrap();
        fs::write(t.path().join("d/a"), [0; 10]).unwrap();
        fs::write(t.path().join("b"), [0; 5]).unwrap();
        std::os::unix::fs::symlink("/", t.path().join("loop")).unwrap();
        let (mut n, mut sum) = (0, 0);
        add_up(t.path(), &AtomicBool::new(false), &mut |s| {
            n += 1;
            sum += s;
        });
        assert_eq!((n, sum), (3, 15));
    }
}
