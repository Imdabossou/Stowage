//! Reading folders, always off the UI thread so a slow or sleeping drive can't freeze the window.

use crate::config::Group;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// Path inside the folder: just the name, or several levels for a search result.
    pub rel: PathBuf,
    /// What to show and match against.
    pub text: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub broken: bool,
    pub exec: bool,
    pub size: u64,
    pub modified: i64,
}

impl Entry {
    /// Reads the details of `dir/rel`, following a link to find out what it points at.
    pub fn read(dir: &Path, rel: PathBuf) -> Entry {
        let path = dir.join(&rel);
        let own = fs::symlink_metadata(&path);
        let is_link = own.as_ref().is_ok_and(|m| m.is_symlink());
        let target = if is_link { fs::metadata(&path) } else { own };
        let mut e = Entry { text: display(&rel), rel, is_link, ..Default::default() };
        match target {
            Ok(m) => {
                e.is_dir = m.is_dir();
                e.exec = m.is_file() && m.permissions().mode() & 0o111 != 0;
                e.size = if m.is_file() { m.len() } else { 0 };
                e.modified = secs(m.modified().ok());
            }
            Err(_) => e.broken = true,
        }
        e
    }

    pub fn hidden(&self) -> bool {
        self.text.starts_with('.') || self.text.contains("/.")
    }
}

/// Control and text-direction characters can make a name look like something it isn't.
pub fn display(p: &Path) -> String {
    p.to_string_lossy()
        .chars()
        .map(
            |c| {
                if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}') {
                    '\u{fffd}'
                } else {
                    c
                }
            },
        )
        .collect()
}

/// Scripts that aren't in the built-in fonts.
pub fn needs_fonts(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0590..=0x1cff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0x20000..=0x3ffff))
}

fn secs(t: Option<SystemTime>) -> i64 {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

pub struct Loaded {
    pub dir: PathBuf,
    /// When each folder that was read last changed.
    pub stamps: HashMap<PathBuf, Option<SystemTime>>,
    pub result: Result<Vec<Entry>, String>,
}

/// Reads `dir`, and the folders inside it that are `open` in a tree.
pub fn load(dir: PathBuf, open: Vec<PathBuf>, wake: impl FnOnce() + Send + 'static) -> mpsc::Receiver<Loaded> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // Taken first, so a change during the read is noticed as one.
        let mut stamps = HashMap::from([(dir.clone(), stamp(&dir))]);
        let read =
            |rel: &Path| fs::read_dir(dir.join(rel)).map(|d| d.flatten().map(|e| Entry::read(&dir, rel.join(e.file_name()))).collect::<Vec<_>>());
        let result = read(Path::new("")).map(|mut v| {
            for o in &open {
                let full = dir.join(o);
                stamps.insert(full.clone(), stamp(&full));
                v.extend(read(o).unwrap_or_default());
            }
            v
        });
        let result = result.map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => "You don't have permission to look in this folder.".to_string(),
            std::io::ErrorKind::NotFound => "This folder doesn't exist.".into(),
            std::io::ErrorKind::NotADirectory => "This is a file, not a folder.".into(),
            _ => format!("This folder couldn't be read: {e}"),
        });
        let _ = tx.send(Loaded { dir, stamps, result });
        wake();
    });
    rx
}

fn stamp(dir: &Path) -> Option<SystemTime> {
    fs::metadata(dir).and_then(|m| m.modified()).ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Column {
    Name,
    Size,
    Modified,
    Type,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sort {
    pub by: Column,
    pub down: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort { by: Column::Name, down: false }
    }
}

/// Folders first, then the chosen column, then the name.
pub fn sort(entries: &mut [Entry], s: Sort) {
    use rayon::slice::ParallelSliceMut;
    entries.par_sort_by(|a, b| {
        let name = || natural(&a.text, &b.text);
        let o = match s.by {
            Column::Name => name(),
            Column::Size => a.size.cmp(&b.size),
            Column::Modified => a.modified.cmp(&b.modified),
            Column::Type => ending(&a.text).cmp(&ending(&b.text)),
        };
        b.is_dir.cmp(&a.is_dir).then(if s.down { o.reverse() } else { o }).then_with(name)
    });
}

/// The part after the last dot, in lower case. Empty without one.
pub fn ending(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Sorts each folder's contents, and puts what's in an open folder right after it.
pub fn arrange(mut entries: Vec<Entry>, s: Sort) -> Vec<Entry> {
    let nested = |e: &Entry| e.rel.components().nth(1).is_some();
    if !entries.iter().any(nested) {
        sort(&mut entries, s);
        return entries;
    }
    let mut by: HashMap<PathBuf, Vec<Entry>> = HashMap::new();
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        by.entry(e.rel.parent().unwrap_or(Path::new("")).into()).or_default().push(e);
    }
    by.values_mut().for_each(|v| sort(v, s));
    fn emit(at: &Path, by: &mut HashMap<PathBuf, Vec<Entry>>, out: &mut Vec<Entry>) {
        for e in by.remove(at).into_iter().flatten() {
            let (rel, dir) = (e.rel.clone(), e.is_dir);
            out.push(e);
            if dir {
                emit(&rel, by, out);
            }
        }
    }
    emit(Path::new(""), &mut by, &mut out);
    out
}

/// Which heading an item goes under, and where that heading comes.
pub fn group(e: &Entry, by: Group, now: i64) -> (u8, &'static str) {
    const DAY: i64 = 86_400;
    match by {
        Group::None => (0, ""),
        Group::Kind if e.is_dir => (0, "Folders"),
        Group::Kind => match &ending(&e.text)[..] {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "jxl" | "ico" | "psd" | "kra"
            | "xcf" | "raw" | "cr2" | "nef" | "arw" | "dng" => (1, "Pictures"),
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "mpg" | "mpeg" | "ogv" => (2, "Videos"),
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "mid" | "midi" | "wma" | "aiff" => (3, "Music and sound"),
            "pdf" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "txt" | "md" | "rtf" | "epub" | "csv" | "tex" => {
                (4, "Documents")
            }
            "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "iso" | "img" => (5, "Archives"),
            "appimage" | "deb" | "rpm" | "exe" | "msi" | "apk" | "jar" | "desktop" | "flatpakref" => (6, "Programs"),
            _ if e.exec => (6, "Programs"),
            _ => (7, "Other files"),
        },
        Group::Date => {
            use chrono::{Local, TimeZone};
            // Days start at midnight here, not a whole number of hours ago.
            let midnight =
                Local.timestamp_opt(now, 0).single().and_then(|t| t.date_naive().and_hms_opt(0, 0, 0)?.and_local_timezone(Local).earliest());
            let today = midnight.map_or(now - DAY, |t| t.timestamp());
            match e.modified {
                t if t >= today => (0, "Today"),
                t if t >= today - DAY => (1, "Yesterday"),
                t if t >= today - 6 * DAY => (2, "Earlier this week"),
                t if t >= today - 30 * DAY => (3, "In the last month"),
                t if t >= today - 365 * DAY => (4, "In the last year"),
                _ => (5, "Older"),
            }
        }
        Group::Size if e.is_dir => (0, "Folders"),
        Group::Size => match e.size {
            1_000_000_000.. => (1, "Over 1 GB"),
            100_000_000.. => (2, "100 MB to 1 GB"),
            1_000_000.. => (3, "1 MB to 100 MB"),
            10_000.. => (4, "10 KB to 1 MB"),
            1.. => (5, "Under 10 KB"),
            0 => (6, "Empty"),
        },
    }
}

/// Case-insensitive, with numbers in number order: "track 2" before "track 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        if c != '0' || !s.is_empty() {
                            s.push(c);
                        }
                    }
                    s
                };
                let (m, n) = (number(&mut x), number(&mut y));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(&n)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                match c.to_lowercase().cmp(d.to_lowercase()) {
                    Ordering::Equal => {}
                    o => return o,
                }
                x.next();
                y.next();
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

pub fn places() -> Vec<Place> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let mut v = vec![Place { name: "Home".into(), path: home.clone() }];
    for d in [dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir(), dirs::audio_dir(), dirs::picture_dir(), dirs::video_dir()]
        .into_iter()
        .flatten()
    {
        // An unset folder points back at home.
        if d != home && d.is_dir() {
            v.push(Place { name: display(Path::new(d.file_name().unwrap_or_default())), path: d });
        }
    }
    v
}

/// Drives and network shares from the kernel's mount table. Doesn't touch the drives themselves.
fn parse_mounts(table: &str) -> Vec<Place> {
    let mut v = vec![Place { name: "This computer".into(), path: "/".into() }];
    for line in table.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let (Some(point), Some(fstype)) = (left.split(' ').nth(4), right.split(' ').next()) else { continue };
        let path = PathBuf::from(unescape(point));
        let network = matches!(fstype, "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" | "fuse.rclone");
        let drive = ["/mnt", "/media", "/run/media"].iter().any(|p| path.starts_with(p)) && !matches!(fstype, "tmpfs" | "autofs" | "ramfs");
        if (network || drive) && !v.iter().any(|p| p.path == path) {
            v.push(Place { name: display(Path::new(path.file_name().unwrap_or_default())), path });
        }
    }
    v
}

/// The table writes spaces and friends as octal, like `\040`.
fn unescape(s: &str) -> OsString {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'\\').then(|| b.get(i + 1..i + 4)).flatten().and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    OsString::from_vec(out)
}

/// Looks at the open folders once a second. Unlike inotify this works on network shares too.
#[derive(Default)]
pub struct Watch {
    pub dirs: Vec<PathBuf>,
    pub stamps: HashMap<PathBuf, Option<SystemTime>>,
    pub places: Vec<Place>,
    pub drives: Vec<Place>,
    /// Every partition with files on it, in use or not.
    pub disks: Vec<crate::drives::Drive>,
}

pub fn watch(wake: impl Fn() + Send + 'static) -> Arc<Mutex<Watch>> {
    let shared = Arc::new(Mutex::new(Watch::default()));
    let weak = Arc::downgrade(&shared);
    std::thread::spawn(move || {
        let places = places();
        let mut table = String::new();
        let mut disks = vec![];
        while let Some(shared) = weak.upgrade() {
            let dirs = shared.lock().unwrap().dirs.clone();
            // Without holding the lock: this is the part that can hang on a dead share.
            let stamps: HashMap<_, _> = dirs.into_iter().map(|d| (d.clone(), stamp(&d))).collect();
            let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            let drives = parse_mounts(&mounts);
            // Asking about drives starts a program, so only do it when one came, went or was mounted.
            let now = mounts + &fs::read_to_string("/proc/partitions").unwrap_or_default();
            if now != table {
                table = now;
                disks = crate::drives::list();
            }
            let mut w = shared.lock().unwrap();
            let changed = w.stamps != stamps || w.drives != drives || w.disks != disks || w.places != places;
            w.stamps = stamps;
            w.drives = drives;
            w.disks.clone_from(&disks);
            w.places.clone_from(&places);
            drop(w);
            if changed {
                wake();
            }
            drop(shared);
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    shared
}

pub fn fmt_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1000.0;
    let mut u = 0;
    while v >= 999.5 && u < 4 {
        v /= 1000.0;
        u += 1;
    }
    if v < 9.95 { format!("{v:.1} {}", UNITS[u]) } else { format!("{v:.0} {}", UNITS[u]) }
}

pub fn fmt_time(secs: i64) -> String {
    use chrono::{Local, TimeZone};
    if secs == 0 {
        return String::new();
    }
    Local.timestamp_opt(secs, 0).single().map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = ["track 10", "Track 2", "track 1", "track 02b", "a"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "track 1", "Track 2", "track 02b", "track 10"]);
    }

    #[test]
    fn folders_stay_first_in_both_directions() {
        let e = |n: &str, d, size| Entry { text: n.into(), is_dir: d, size, ..Default::default() };
        let mut v = vec![e("big", false, 9), e("dir", true, 0), e("small", false, 1)];
        sort(&mut v, Sort { by: Column::Size, down: true });
        assert_eq!(v.iter().map(|e| &*e.text).collect::<Vec<_>>(), ["dir", "big", "small"]);
    }

    #[test]
    fn a_tree_keeps_contents_under_their_folder() {
        let e = |n: &str, d| Entry { rel: n.into(), text: n.into(), is_dir: d, ..Default::default() };
        let v = arrange(
            vec![e("b", true), e("z", false), e("b/2", false), e("a", true), e("b/c/x", false), e("b/c", true), e("gone/x", false)],
            Sort::default(),
        );
        assert_eq!(v.iter().map(|e| &*e.text).collect::<Vec<_>>(), ["a", "b", "b/c", "b/c/x", "b/2", "z"]);
    }

    #[test]
    fn groups() {
        let e = |n: &str, size, modified| Entry { text: n.into(), size, modified, ..Default::default() };
        let now = 1_790_000_000;
        assert_eq!(group(&e("d/a.TAR.gz", 0, 0), Group::Kind, now).1, "Archives");
        assert_eq!(group(&e(".bashrc", 0, 0), Group::Kind, now).1, "Other files");
        assert_eq!(
            [now, now - 90_000 - 86_400 * 2, now - 86_400 * 20, 0].map(|t| group(&e("a", 0, t), Group::Date, now).1),
            ["Today", "Earlier this week", "In the last month", "Older"]
        );
        assert_eq!([0, 9, 2_000_000].map(|s| group(&e("a", s, 0), Group::Size, now).1), ["Empty", "Under 10 KB", "1 MB to 100 MB"]);
    }

    #[test]
    fn mounts_are_unescaped_and_filtered() {
        let t = "36 35 98:0 / /run/media/me/My\\040Disk rw shared:1 - ext4 /dev/sdb1 rw\n1 2 0:1 / /proc rw - proc proc rw\n3 4 0:5 / /srv/share rw - cifs //x/y rw\n";
        let v = parse_mounts(t);
        assert_eq!(v.iter().map(|p| p.path.to_str().unwrap()).collect::<Vec<_>>(), ["/", "/run/media/me/My Disk", "/srv/share"]);
    }

    #[test]
    fn sizes_and_misleading_names() {
        assert_eq!([fmt_size(999), fmt_size(1500), fmt_size(999_999), fmt_size(25_000_000)], ["999 B", "1.5 KB", "1.0 MB", "25 MB"]);
        assert_eq!(display(Path::new("cv\u{202e}fdp.sh")), "cv\u{fffd}fdp.sh");
    }
}
