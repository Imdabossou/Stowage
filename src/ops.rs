//! Everything that changes files. Three rules hold throughout:
//!
//! 1. Nothing is ever overwritten. "Replace" sends the old item to the Trash first.
//! 2. A copy is built under a temporary name and renamed into place once complete, so a
//!    half-finished copy never looks like a finished one.
//! 3. Nothing the user had is permanently deleted. The one exception is the last step of a move to
//!    another drive, which removes each original only after its copy is safely written.

use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    KeepBoth,
    Skip,
    Replace,
}

#[derive(Clone, Debug)]
pub enum Job {
    Copy { items: Vec<PathBuf>, dest: PathBuf, clash: Option<Clash> },
    Move { items: Vec<PathBuf>, dest: PathBuf, clash: Option<Clash> },
    Trash(Vec<PathBuf>),
    Rename { from: PathBuf, name: OsString },
    NewFolder { dir: PathBuf, name: OsString },
    NewFile { dir: PathBuf, name: OsString },
    Undo(Record),
}

#[derive(Clone, Debug)]
pub enum Step {
    Created(PathBuf),
    Moved { from: PathBuf, to: PathBuf },
    Trashed(trash::TrashItem),
}

/// What a finished job did, so it can be undone.
#[derive(Clone, Debug)]
pub struct Record {
    pub label: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub label: String,
    pub record: Option<Record>,
    pub errors: Vec<String>,
    pub cancelled: bool,
    /// Names already present in the destination. Nothing was done; ask, then resubmit the job.
    pub clashes: Option<(Job, Vec<String>)>,
    /// New paths, for selecting them in the list.
    pub created: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Progress {
    pub label: Mutex<String>,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub waiting: AtomicUsize,
    cancel: AtomicBool,
    stop: AtomicBool,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    /// Cancels this job and everything queued behind it, for quitting.
    pub fn stop_all(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    fn check(&self) -> io::Result<()> {
        if self.cancelled() { Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")) } else { Ok(()) }
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed) || self.stop.load(Ordering::Relaxed)
    }
}

/// Runs jobs one after another on a background thread.
pub struct Worker {
    jobs: mpsc::Sender<Job>,
    pub done: mpsc::Receiver<Outcome>,
    pub progress: Arc<Progress>,
}

impl Worker {
    pub fn start(wake: impl Fn() + Send + 'static) -> Worker {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (outbox, done) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        std::thread::spawn(move || {
            for job in inbox {
                p.cancel.store(false, Ordering::Relaxed);
                p.done.store(0, Ordering::Relaxed);
                p.total.store(0, Ordering::Relaxed);
                *p.label.lock().unwrap() = describe(&job, true);
                wake();
                let out = if p.cancelled() { Outcome { cancelled: true, ..Default::default() } } else { run(job, &p) };
                p.waiting.fetch_sub(1, Ordering::Relaxed);
                if outbox.send(out).is_err() {
                    return;
                }
                wake();
            }
        });
        Worker { jobs, done, progress }
    }

    pub fn submit(&self, job: Job) {
        self.progress.waiting.fetch_add(1, Ordering::Relaxed);
        let _ = self.jobs.send(job);
    }

    pub fn busy(&self) -> bool {
        self.progress.waiting.load(Ordering::Relaxed) > 0
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}

fn describe(job: &Job, active: bool) -> String {
    let what = |items: &[PathBuf]| match items {
        [one] => format!("\u{201c}{}\u{201d}", name_of(one)),
        _ => format!("{} items", items.len()),
    };
    let verb = |a: &'static str, b: &'static str| if active { a } else { b };
    match job {
        Job::Copy { items, dest, .. } => format!("{} {} to {}", verb("Copying", "Copied"), what(items), name_of(dest)),
        Job::Move { items, dest, .. } => format!("{} {} to {}", verb("Moving", "Moved"), what(items), name_of(dest)),
        Job::Trash(items) => format!("{} {} to the Trash", verb("Moving", "Moved"), what(items)),
        Job::Rename { from, name } => {
            format!("{} \u{201c}{}\u{201d} to \u{201c}{}\u{201d}", verb("Renaming", "Renamed"), name_of(from), name.to_string_lossy())
        }
        Job::NewFolder { name, .. } => format!("{} folder \u{201c}{}\u{201d}", verb("Creating", "Created"), name.to_string_lossy()),
        Job::NewFile { name, .. } => format!("{} file \u{201c}{}\u{201d}", verb("Creating", "Created"), name.to_string_lossy()),
        Job::Undo(r) => format!("{}: {}", verb("Undoing", "Undone"), r.label),
    }
}

pub fn run(job: Job, p: &Progress) -> Outcome {
    let mut out = Outcome { label: describe(&job, false), ..Default::default() };
    let mut steps = vec![];
    match job {
        Job::Copy { .. } | Job::Move { .. } => transfer(job, p, &mut steps, &mut out),
        Job::Trash(items) => {
            for item in items {
                if p.cancelled() {
                    out.cancelled = true;
                    break;
                }
                match to_trash(&item) {
                    Ok(Some(t)) => steps.push(Step::Trashed(t)),
                    Ok(None) => {
                        out.errors.push(format!("{} is in the Trash, but it can only be restored from there, not with Undo.", name_of(&item)))
                    }
                    Err(e) => out.errors.push(e),
                }
            }
        }
        Job::Rename { from, name } => {
            let to = from.with_file_name(&name);
            match check_name(&name).and_then(|()| rename_new(&from, &to).map_err(|e| explain(&to, &e))) {
                Ok(()) => {
                    out.created.push(to.clone());
                    steps.push(Step::Moved { from, to });
                }
                Err(e) => out.errors.push(e),
            }
        }
        Job::NewFolder { dir, name } => create(&dir, &name, &mut out, &mut steps, |p| fs::create_dir(p)),
        Job::NewFile { dir, name } => {
            create(&dir, &name, &mut out, &mut steps, |p| OpenOptions::new().write(true).create_new(true).open(p).map(drop));
        }
        Job::Undo(record) => {
            undo(record, p, &mut out);
            return out;
        }
    }
    if !steps.is_empty() {
        out.record = Some(Record { label: out.label.clone(), steps });
    }
    out
}

fn create(dir: &Path, name: &OsStr, out: &mut Outcome, steps: &mut Vec<Step>, make: impl Fn(&Path) -> io::Result<()>) {
    let path = dir.join(name);
    match check_name(name).and_then(|()| make(&path).map_err(|e| explain(&path, &e))) {
        Ok(()) => {
            out.created.push(path.clone());
            steps.push(Step::Created(path));
        }
        Err(e) => out.errors.push(e),
    }
}

pub fn check_name(name: &OsStr) -> Result<(), String> {
    let b = name.as_encoded_bytes();
    if b.is_empty() || b == b"." || b == b".." || b.contains(&b'/') || b.contains(&0) {
        return Err(
            "That name can't be used. A name can't be empty, \u{201c}.\u{201d} or \u{201c}..\u{201d}, and can't contain \u{201c}/\u{201d}.".into()
        );
    }
    Ok(())
}

fn explain(path: &Path, e: &io::Error) -> String {
    let name = name_of(path);
    match e.kind() {
        io::ErrorKind::AlreadyExists => format!("\u{201c}{name}\u{201d} already exists."),
        io::ErrorKind::PermissionDenied => format!("You don't have permission to change \u{201c}{name}\u{201d}."),
        io::ErrorKind::NotFound => format!("\u{201c}{name}\u{201d} no longer exists."),
        io::ErrorKind::StorageFull => format!("The drive is full, so \u{201c}{name}\u{201d} couldn't be written."),
        _ => format!("{name}: {e}"),
    }
}

fn exists(p: &Path) -> bool {
    !matches!(fs::symlink_metadata(p), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Renames without ever replacing something at `to`.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // Some network filesystems don't know the flag: check first instead.
        Err(e) if e == rustix::io::Errno::INVAL || e == rustix::io::Errno::NOSYS || e == rustix::io::Errno::NOTSUP => {
            if exists(to) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        Err(e) => Err(e.into()),
    }
}

/// The real location of `p` itself: links in its parent folders are resolved, but not a final one.
fn real(p: &Path) -> io::Result<PathBuf> {
    match (p.parent(), p.file_name()) {
        (Some(dir), Some(name)) => Ok(fs::canonicalize(dir)?.join(name)),
        _ => fs::canonicalize(p),
    }
}

/// Moves one item to the Trash and finds its Trash entry, which Undo needs.
fn to_trash(path: &Path) -> Result<Option<trash::TrashItem>, String> {
    let full = real(path).map_err(|e| explain(path, &e))?;
    if !exists(&full) {
        return Err(explain(path, &io::ErrorKind::NotFound.into()));
    }
    trash::delete(&full).map_err(|e| format!("{} couldn't be moved to the Trash, so it was left alone: {e}", name_of(path)))?;
    let items = trash::os_limited::list().unwrap_or_default();
    // Older items from the same place may still be in there, so take the newest.
    let written = |t: &trash::TrashItem| fs::metadata(&t.id).and_then(|m| m.modified()).ok();
    Ok(items.into_iter().filter(|t| t.original_path() == full).max_by_key(written))
}

fn undo(record: Record, p: &Progress, out: &mut Outcome) {
    let mut left = vec![];
    for step in record.steps.into_iter().rev() {
        if p.cancelled() {
            out.cancelled = true;
            left.push(step);
            continue;
        }
        let result = match &step {
            // Even undoing a copy goes to the Trash, in case it was edited since.
            Step::Created(path) => to_trash(path).map(drop),
            Step::Moved { from, to } => move_one(to, from, p).map_err(|e| explain(from, &e)),
            Step::Trashed(item) => trash::os_limited::restore_all([item.clone()]).map_err(|e| match e {
                trash::Error::RestoreCollision { path, .. } => {
                    format!("\u{201c}{}\u{201d} can't be restored because something with that name is there now.", name_of(&path))
                }
                e => format!("\u{201c}{}\u{201d} couldn't be restored from the Trash: {e}", item.name.to_string_lossy()),
            }),
        };
        if let Err(e) = result {
            out.errors.push(e);
            left.push(step);
        }
    }
    if !left.is_empty() {
        left.reverse();
        out.record = Some(Record { label: record.label, steps: left });
    }
}

/// "photo.jpg" -> "photo (2).jpg", the first one that's free.
fn free_name(dir: &Path, name: &OsStr, is_dir: bool) -> PathBuf {
    let (stem, ext) = match (is_dir, Path::new(name).extension(), Path::new(name).file_stem()) {
        (false, Some(e), Some(s)) => (s.to_owned(), Some(e.to_owned())),
        _ => (name.to_owned(), None),
    };
    (2u64..)
        .map(|n| {
            let mut s = stem.clone();
            s.push(format!(" ({n})"));
            if let Some(e) = &ext {
                s.push(".");
                s.push(e);
            }
            dir.join(s)
        })
        .find(|c| !exists(c))
        .unwrap()
}

fn transfer(job: Job, p: &Progress, steps: &mut Vec<Step>, out: &mut Outcome) {
    let again = job.clone();
    let (items, dest, clash, moving) = match job {
        Job::Copy { items, dest, clash } => (items, dest, clash, false),
        Job::Move { items, dest, clash } => (items, dest, clash, true),
        _ => unreachable!(),
    };
    let dest = match fs::canonicalize(&dest) {
        Ok(d) if d.is_dir() => d,
        Ok(_) => return out.errors.push(format!("{} isn't a folder.", name_of(&dest))),
        Err(e) => return out.errors.push(explain(&dest, &e)),
    };

    let mut plan = vec![];
    let mut clashes = vec![];
    let mut taken = BTreeSet::new();
    for item in items {
        let src = match real(&item).and_then(|r| fs::symlink_metadata(&r).map(|m| (r, m))) {
            Ok(v) => v,
            Err(e) => {
                out.errors.push(explain(&item, &e));
                continue;
            }
        };
        let (src, meta) = src;
        let Some(name) = src.file_name().map(OsStr::to_owned) else {
            out.errors.push("The top of the file system can't be copied or moved.".into());
            continue;
        };
        if meta.is_dir() && dest.starts_with(&src) {
            out.errors.push(format!("\u{201c}{}\u{201d} can't go inside itself.", name_of(&src)));
            continue;
        }
        let here = src.parent() == Some(&dest);
        if here && moving {
            continue;
        }
        let target = dest.join(&name);
        // Two search results can share a name, so clashes inside the batch count too.
        if !here && (exists(&target) || !taken.insert(name)) {
            clashes.push(name_of(&src));
        }
        plan.push((src, meta, target, here));
    }
    if !clashes.is_empty() && clash.is_none() {
        out.clashes = Some((again, clashes));
        return;
    }
    if !moving {
        let total = plan.iter().map(|(src, ..)| tree_size(src, p)).sum();
        p.total.store(total, Ordering::Relaxed);
    }

    for (src, meta, mut target, here) in plan {
        if p.cancelled() {
            out.cancelled = true;
            break;
        }
        let mut replace = false;
        if here {
            target = free_name(&dest, target.file_name().unwrap(), meta.is_dir());
        } else if let Ok(old) = fs::symlink_metadata(&target) {
            match clash {
                Some(Clash::Skip) => continue,
                Some(Clash::KeepBoth) => target = free_name(&dest, target.file_name().unwrap(), meta.is_dir()),
                Some(Clash::Replace) => {
                    if src.starts_with(&target) || (old.dev() == meta.dev() && old.ino() == meta.ino()) {
                        out.errors.push(format!("\u{201c}{}\u{201d} can't replace itself or the folder it's in.", name_of(&src)));
                        continue;
                    }
                    replace = true;
                }
                None => {
                    out.errors.push(explain(&target, &io::ErrorKind::AlreadyExists.into()));
                    continue;
                }
            }
        }
        match put(&src, &target, moving, replace, p, steps) {
            Ok(()) => {
                out.created.push(target.clone());
            }
            Err(_) if p.cancelled() => {
                out.cancelled = true;
                break;
            }
            Err(e) => out.errors.push(e),
        }
    }
}

/// Brings one item to `target`, sending whatever is there to the Trash if `replace` is set.
fn put(src: &Path, target: &Path, moving: bool, replace: bool, p: &Progress, steps: &mut Vec<Step>) -> Result<(), String> {
    // A copy is finished before the old item is touched, so a failure leaves everything as it was.
    let ready = if moving { None } else { Some(stage(src, target, false, p).map_err(|e| explain(src, &e))?.0) };
    let mut old = None;
    if replace {
        match to_trash(target) {
            Ok(t) => old = t,
            Err(e) => {
                ready.iter().for_each(|r| discard(r));
                return Err(e);
            }
        }
    }
    let result = match &ready {
        Some(tmp) => rename_new(tmp, target).inspect_err(|_| discard(tmp)),
        None => move_one(src, target, p),
    };
    match result {
        Ok(()) => {
            steps.extend(old.map(Step::Trashed));
            steps.push(if moving { Step::Moved { from: src.into(), to: target.into() } } else { Step::Created(target.into()) });
            Ok(())
        }
        Err(e) => {
            if let Some(t) = old
                && trash::os_limited::restore_all([t.clone()]).is_err()
            {
                steps.push(Step::Trashed(t));
            }
            // A move can fail after its copy is in place; that copy still belongs in the record.
            if moving && exists(target) && exists(src) && !replace {
                steps.push(Step::Created(target.into()));
            }
            Err(explain(src, &e))
        }
    }
}

fn move_one(src: &Path, target: &Path, p: &Progress) -> io::Result<()> {
    match rename_new(src, target) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
        other => return other,
    }
    p.total.fetch_add(tree_size(src, p), Ordering::Relaxed);
    let (tmp, copied) = stage(src, target, true, p)?;
    if let Err(e) = rename_new(&tmp, target) {
        discard(&tmp);
        return Err(e);
    }
    remove_copied(copied).map_err(|e| io::Error::other(format!("copied, but part of the original couldn't be removed ({e})")))
}

/// An original and what it looked like when it was copied.
type Copied = Vec<(PathBuf, Metadata)>;

/// Removes exactly what was copied. Anything added or changed in the meantime stays.
fn remove_copied(copied: Copied) -> io::Result<()> {
    let mut first = None;
    for (path, then) in copied.into_iter().rev() {
        let result = fs::symlink_metadata(&path).and_then(|now| {
            if then.is_dir() {
                fs::remove_dir(&path)
            } else if same(&then, &now) {
                fs::remove_file(&path)
            } else {
                Err(io::Error::other(format!("{} changed while it was being moved", name_of(&path))))
            }
        });
        if let Err(e) = result {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.ino() == b.ino() && a.dev() == b.dev() && a.len() == b.len() && a.mtime() == b.mtime() && a.mtime_nsec() == b.mtime_nsec()
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Copies `src` next to `target` under a temporary name.
fn stage(src: &Path, target: &Path, moving: bool, p: &Progress) -> io::Result<(PathBuf, Copied)> {
    let tmp = target.with_file_name(format!(".stowage-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    if exists(&tmp) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let mut copied = vec![];
    let dev = fs::symlink_metadata(src)?.dev();
    match copy_tree(src, &tmp, moving.then_some(dev), &mut copied, p) {
        Ok(()) => Ok((tmp, copied)),
        Err(e) => {
            discard(&tmp);
            Err(e)
        }
    }
}

/// Removes our own unfinished copy.
fn discard(tmp: &Path) {
    let _ = match fs::symlink_metadata(tmp) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(tmp),
        Ok(_) => fs::remove_file(tmp),
        Err(_) => Ok(()),
    };
}

/// `only_dev` is set for moves, which must not reach into another drive mounted inside the folder.
fn copy_tree(src: &Path, dst: &Path, only_dev: Option<u64>, copied: &mut Copied, p: &Progress) -> io::Result<()> {
    p.check()?;
    let meta = fs::symlink_metadata(src)?;
    let kind = meta.file_type();
    let in_file = |e: io::Error| if e.kind() == io::ErrorKind::Other { e } else { io::Error::new(e.kind(), format!("{}: {e}", src.display())) };
    if kind.is_symlink() {
        symlink(fs::read_link(src)?, dst)?;
        copied.push((src.into(), meta));
    } else if kind.is_dir() {
        if only_dev.is_some_and(|d| d != meta.dev()) {
            return Err(io::Error::other(format!("{} is a separate drive or volume, so it can't be moved as part of a folder", name_of(src))));
        }
        fs::create_dir(dst)?;
        copied.push((src.into(), meta.clone()));
        for entry in fs::read_dir(src).map_err(in_file)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()), only_dev, copied, p)?;
        }
        // Last, because a read-only folder couldn't be filled.
        finish(&File::open(dst)?, &meta);
    } else if kind.is_file() {
        copy_file(src, dst, &meta, only_dev.is_some(), p).map_err(in_file)?;
        copied.push((src.into(), meta));
    } else {
        return Err(io::Error::other(format!("{} is a device, pipe or socket, which can't be copied", name_of(src))));
    }
    Ok(())
}

fn copy_file(src: &Path, dst: &Path, meta: &Metadata, sync: bool, p: &Progress) -> io::Result<()> {
    const CHUNK: u64 = 8 * 1024 * 1024;
    // O_NOFOLLOW and O_NONBLOCK: don't be tricked by a link or pipe swapped in since the check.
    let flags = (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32;
    let from = OpenOptions::new().read(true).custom_flags(flags).open(src)?;
    if !same(meta, &from.metadata()?) {
        return Err(io::Error::other(format!("{} changed while it was being copied", name_of(src))));
    }
    let mut to = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dst)?;
    // btrfs and XFS can share the data instead of copying it.
    if rustix::fs::ioctl_ficlone(&to, &from).is_ok() {
        p.done.fetch_add(meta.len(), Ordering::Relaxed);
    } else {
        loop {
            p.check()?;
            let n = io::copy(&mut io::Read::take(&from, CHUNK), &mut to)?;
            if n == 0 {
                break;
            }
            p.done.fetch_add(n, Ordering::Relaxed);
        }
    }
    if !same(meta, &from.metadata()?) {
        return Err(io::Error::other(format!("{} changed while it was being copied", name_of(src))));
    }
    copy_user_xattrs(&from, &to);
    finish(&to, meta);
    if sync {
        to.sync_all()?;
    }
    Ok(())
}

/// Permissions and dates. Best effort: FAT and network drives can't store all of them.
fn finish(to: &File, meta: &Metadata) {
    let _ = to.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777));
    if let Ok(m) = meta.modified() {
        let _ = to.set_times(fs::FileTimes::new().set_modified(m).set_accessed(meta.accessed().unwrap_or(m)));
    }
}

/// Tags and comments set in other file managers live here.
fn copy_user_xattrs(from: &File, to: &File) {
    let mut names = vec![0u8; 65536];
    let Ok(n) = rustix::fs::flistxattr(from, &mut names[..]) else { return };
    for name in names[..n].split(|b| *b == 0).filter(|n| n.starts_with(b"user.")) {
        let mut value = vec![0u8; 65536];
        if let Ok(len) = rustix::fs::fgetxattr(from, name, &mut value[..]) {
            let _ = rustix::fs::fsetxattr(to, name, &value[..len], rustix::fs::XattrFlags::empty());
        }
    }
}

fn tree_size(path: &Path, p: &Progress) -> u64 {
    if p.cancelled() {
        return 0;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::read_dir(path).map(|d| d.flatten().map(|e| tree_size(&e.path(), p)).sum()).unwrap_or(0),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
