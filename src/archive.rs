//! Looking inside archives, unpacking them, and making ZIP files.
//! ZIP is handled here. Everything else goes through `bsdtar`, which refuses unsafe paths itself.

use crate::ops::Progress;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

const ENDINGS: &[&str] = &[
    ".zip", ".cbz", ".jar", ".apk", ".epub", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz", ".tar.zst", ".tzst", ".7z", ".rar",
    ".cbr", ".iso", ".cpio", ".deb", ".rpm",
];

/// The name without its archive ending, or nothing if it isn't an archive.
pub fn stem(name: &str) -> Option<&str> {
    let lower = name.to_ascii_lowercase();
    let end = ENDINGS.iter().filter(|e| lower.ends_with(**e) && lower.len() > e.len()).map(|e| e.len()).max()?;
    Some(&name[..name.len() - end])
}

pub fn is_zip(path: &Path) -> bool {
    let mut start = [0; 4];
    File::open(path).and_then(|mut f| f.read_exact(&mut start)).is_ok() && matches!(&start, b"PK\x03\x04" | b"PK\x05\x06")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

/// Plain steps down only: nothing that leads out of the folder it's unpacked into.
fn tidy(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir | Component::RootDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn zip_problem(e: ZipError) -> io::Error {
    match e {
        ZipError::Io(e) => e,
        ZipError::UnsupportedArchive(t) if t == ZipError::PASSWORD_REQUIRED => {
            io::Error::other("it needs a password, which Stowage can't ask for yet")
        }
        e => io::Error::other(e.to_string()),
    }
}

fn zip_time(t: Option<zip::DateTime>) -> i64 {
    let day = t.and_then(|t| {
        let d = chrono::NaiveDate::from_ymd_opt(t.year().into(), t.month().into(), t.day().into())?;
        d.and_hms_opt(t.hour().into(), t.minute().into(), t.second().into())?.and_local_timezone(chrono::Local).earliest()
    });
    day.map_or(0, |d| d.timestamp())
}

/// Everything in the archive, in its own order.
pub fn list(path: &Path, stop: &AtomicBool) -> io::Result<Vec<Item>> {
    if !is_zip(path) {
        return list_other(path, stop);
    }
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_problem)?;
    let mut out = vec![];
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(zip_problem)?;
        if let Some(path) = f.enclosed_name().and_then(|p| tidy(&p)) {
            out.push(Item { path, is_dir: f.is_dir(), size: f.size(), modified: zip_time(f.last_modified()) });
        }
    }
    Ok(out)
}

fn bsdtar() -> Command {
    let mut c = Command::new("bsdtar");
    // The passphrase only stops it waiting for one in the terminal Stowage was started from.
    c.args(["--passphrase", "-"]).env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    c
}

fn spawn(c: &mut Command) -> io::Result<Child> {
    c.spawn().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::other("the program bsdtar is needed for this kind of archive. It comes with the libarchive package"),
        _ => e,
    })
}

fn complaint(text: &str) -> io::Error {
    let line = text.lines().map(|l| l.trim_start_matches("bsdtar: ")).find(|l| !l.is_empty()).unwrap_or("it can't be read");
    io::Error::other(line.to_string())
}

fn list_other(path: &Path, stop: &AtomicBool) -> io::Result<Vec<Item>> {
    let mut from = std::ffi::OsString::from("@");
    from.push(path);
    let mut child = spawn(
        bsdtar().args(["-cf", "-", "--format=mtree", "--options=!all,type,size,time"]).arg(from).stdout(Stdio::piped()).stderr(Stdio::piped()),
    )?;
    let mut err = child.stderr.take().unwrap();
    let said = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let (tx, lines) = std::sync::mpsc::channel();
    let from = BufReader::new(child.stdout.take().unwrap());
    std::thread::spawn(move || from.lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
    let mut out = vec![];
    // One big file inside can take minutes, so don't wait for the next line to notice `stop`.
    loop {
        use std::sync::mpsc::RecvTimeoutError::*;
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            break;
        }
        match lines.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(l) => out.extend(mtree(&l)),
            Err(Timeout) => {}
            Err(Disconnected) => break,
        }
    }
    let ok = child.wait()?.success();
    let said = said.join().unwrap_or_default();
    if !ok && out.is_empty() { Err(complaint(&said)) } else { Ok(out) }
}

/// One line of the listing, like `./a\040b.txt time=12.0 type=file size=3`.
fn mtree(line: &str) -> Option<Item> {
    let mut words = line.split(' ').filter(|w| !w.is_empty());
    let name = words.next().filter(|n| !n.starts_with(['#', '/']))?;
    let mut item = Item { path: PathBuf::new(), is_dir: false, size: 0, modified: 0 };
    for (key, value) in words.filter_map(|w| w.split_once('=')) {
        match key {
            "type" => item.is_dir = value == "dir",
            "size" => item.size = value.parse().unwrap_or(0),
            "time" => item.modified = value.split('.').next()?.parse().unwrap_or(0),
            _ => {}
        }
    }
    let (b, mut raw, mut i) = (name.as_bytes(), vec![], 0);
    while i < b.len() {
        match b.get(i + 1..i + 4).filter(|_| b[i] == b'\\').and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok()) {
            Some(c) => {
                raw.push(c);
                i += 4;
            }
            None => {
                raw.push(b[i]);
                i += 1;
            }
        }
    }
    item.path = tidy(Path::new(&std::ffi::OsString::from_vec(raw)))?;
    Some(item)
}

/// Unpacks into `into`, an empty folder. `picks` limits it to these items and what's below them.
/// Returns what had to be left out.
pub fn unpack(archive: &Path, picks: &[PathBuf], into: &Path, p: &Progress) -> io::Result<Vec<String>> {
    if is_zip(archive) { unpack_zip(archive, picks, into, p) } else { unpack_other(archive, picks, into, p).map(|()| vec![]) }
}

fn unpack_zip(archive: &Path, picks: &[PathBuf], into: &Path, p: &Progress) -> io::Result<Vec<String>> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(zip_problem)?;
    let picks: HashSet<&Path> = picks.iter().map(PathBuf::as_path).collect();
    let (mut plan, mut left_out, mut total) = (vec![], vec![], 0u64);
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(zip_problem)?;
        let Some(path) = f.enclosed_name().and_then(|n| tidy(&n)) else {
            let name = String::from_utf8_lossy(f.name_raw()).into_owned();
            left_out.push(format!("\u{201c}{name}\u{201d} was left out because its path isn't safe."));
            continue;
        };
        if picks.is_empty() || path.ancestors().any(|a| picks.contains(a)) {
            total = total.saturating_add(f.size());
            plan.push((i, path));
        }
    }
    let disk = rustix::fs::statvfs(into)?;
    // Some network drives don't say how big they are.
    if disk.f_blocks > 0 && total > disk.f_bavail.saturating_mul(disk.f_frsize) {
        return Err(io::ErrorKind::StorageFull.into());
    }
    p.total.store(total, Ordering::Relaxed);
    let mut links = vec![];
    for (i, path) in plan {
        p.check()?;
        let mut f = zip.by_index(i).map_err(zip_problem)?;
        let to = into.join(&path);
        if f.is_dir() {
            fs::create_dir_all(&to)?;
            continue;
        }
        fs::create_dir_all(to.parent().unwrap())?;
        if f.is_symlink() {
            let mut target = vec![];
            f.take(4096).read_to_end(&mut target)?;
            links.push((std::ffi::OsString::from_vec(target), to));
            continue;
        }
        // Only whether it can be run is kept. The rest follows this computer's own rules.
        let mode = if f.unix_mode().is_some_and(|m| m & 0o111 != 0) { 0o777 } else { 0o666 };
        let named =
            |e: io::Error| if e.kind() == io::ErrorKind::Interrupted { e } else { io::Error::new(e.kind(), format!("{}: {e}", path.display())) };
        let mut out = OpenOptions::new().write(true).create_new(true).mode(mode).open(&to).map_err(named)?;
        let (size, modified) = (f.size(), zip_time(f.last_modified()));
        // One byte more than it claims is enough to catch a file made to fill the drive.
        let mut from = (&mut f).take(size.saturating_add(1));
        let mut done = 0;
        let mut piece = vec![0; 256 << 10];
        loop {
            p.check()?;
            let n = from.read(&mut piece).map_err(named)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > size {
                return Err(named(io::Error::other("it's larger than the archive says")));
            }
            out.write_all(&piece[..n]).map_err(named)?;
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        if modified > 0 {
            let _ = out.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(modified as u64));
        }
    }
    // Last, when every folder is already there, so nothing can be written through a link.
    for (target, at) in links {
        symlink(target, at)?;
    }
    Ok(left_out)
}

fn unpack_other(archive: &Path, picks: &[PathBuf], into: &Path, p: &Progress) -> io::Result<()> {
    let mut c = bsdtar();
    c.arg("-xf").arg(archive).arg("-C").arg(into).arg("--no-same-owner");
    if !picks.is_empty() {
        // From a file, because there can be too many for a command line. Names are patterns, so escape them.
        let list = into.join(".stowage-names");
        let mut text = vec![];
        for pick in picks {
            for &b in pick.as_os_str().as_bytes() {
                if b"*?[]\\".contains(&b) {
                    text.push(b'\\');
                }
                text.push(b);
            }
            text.push(0);
        }
        fs::write(&list, text)?;
        c.args(["--null", "-T"]).arg(&list);
    }
    let mut child = spawn(c.stdout(Stdio::null()).stderr(Stdio::piped()))?;
    let mut err = child.stderr.take().unwrap();
    let said = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let status = loop {
        if let Err(e) = p.check() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        match child.try_wait()? {
            Some(s) => break s,
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    if !picks.is_empty() {
        fs::remove_file(into.join(".stowage-names"))?;
    }
    let said = said.join().unwrap_or_default();
    if status.success() { Ok(()) } else { Err(complaint(&said)) }
}

/// Writes `items` into a new ZIP file at `to`. Returns what had to be left out.
pub fn pack(items: &[PathBuf], to: &Path, p: &Progress) -> io::Result<Vec<String>> {
    let file = OpenOptions::new().write(true).create_new(true).open(to)?;
    let mut zip = ZipWriter::new(BufWriter::new(file)).set_auto_large_file();
    let mut left_out = vec![];
    let own = fs::symlink_metadata(to)?;
    let mut used = HashSet::new();
    for item in items {
        // Search results from different folders can share a name.
        let old = Path::new(item.file_name().unwrap_or_default());
        let mut name = old.to_path_buf();
        let mut n = 2;
        while !used.insert(name.clone()) {
            let mut s = old.file_stem().unwrap_or_default().to_owned();
            s.push(format!(" ({n})"));
            if let Some(e) = old.extension() {
                s.push(".");
                s.push(e);
            }
            (name, n) = (s.into(), n + 1);
        }
        add(&mut zip, item, &name, (own.dev(), own.ino()), &mut left_out, p)?;
    }
    zip.finish().map_err(zip_problem)?.into_inner().map_err(|e| e.into_error())?;
    Ok(left_out)
}

fn add(zip: &mut ZipWriter<BufWriter<File>>, from: &Path, name: &Path, own: (u64, u64), left_out: &mut Vec<String>, p: &Progress) -> io::Result<()> {
    p.check()?;
    let m = fs::symlink_metadata(from)?;
    if (m.dev(), m.ino()) == own {
        return Ok(());
    }
    let named = |e: io::Error| if e.kind() == io::ErrorKind::Interrupted { e } else { io::Error::new(e.kind(), format!("{}: {e}", from.display())) };
    let Some(text) = name.to_str() else {
        left_out.push(format!("\u{201c}{}\u{201d} was left out because its name can't be written in a ZIP file.", name.to_string_lossy()));
        return Ok(());
    };
    let mut how = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(m.mode() & 0o777)
        .large_file(m.len() > 0xf000_0000);
    if let Some(t) = chrono::DateTime::from_timestamp(m.mtime(), 0) {
        use chrono::{Datelike, Timelike};
        let t = t.with_timezone(&chrono::Local);
        let part = |n: u32| n as u8;
        let year = u16::try_from(t.year()).unwrap_or(0);
        if let Ok(t) = zip::DateTime::from_date_and_time(year, part(t.month()), part(t.day()), part(t.hour()), part(t.minute()), part(t.second())) {
            how = how.last_modified_time(t);
        }
    }
    if m.is_symlink() {
        let target = fs::read_link(from)?;
        zip.add_symlink(text, target.to_string_lossy(), how).map_err(zip_problem)
    } else if m.is_dir() {
        zip.add_directory(text, how).map_err(zip_problem)?;
        let mut inside: Vec<_> = fs::read_dir(from).map_err(named)?.collect::<io::Result<_>>()?;
        inside.sort_by_key(|e| e.file_name());
        for e in inside {
            add(zip, &e.path(), &name.join(e.file_name()), own, left_out, p)?;
        }
        Ok(())
    } else if m.is_file() {
        let mut f = File::open(from).map_err(named)?;
        zip.start_file(text, how).map_err(zip_problem)?;
        let mut piece = vec![0; 256 << 10];
        loop {
            p.check()?;
            let n = f.read(&mut piece).map_err(named)?;
            if n == 0 {
                return Ok(());
            }
            zip.write_all(&piece[..n])?;
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
    } else {
        left_out.push(format!("\u{201c}{text}\u{201d} was left out because it isn't a file or folder."));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_archives_by_name() {
        assert_eq!(["a.zip", "b.TAR.GZ", "c.txt", ".zip", "d.gz"].map(stem), [Some("a"), Some("b"), None, None, None]);
    }

    #[test]
    fn reads_listing_lines() {
        let i = mtree(r"./a/\303\251\040\052.txt time=1797614074.5 type=file size=3").unwrap();
        assert_eq!(i, Item { path: "a/é *.txt".into(), is_dir: false, size: 3, modified: 1797614074 });
        assert!(mtree("#mtree").is_none() && mtree("./../x type=file").is_none() && mtree(". type=dir").is_none());
    }
}
