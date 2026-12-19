//! Everything that changes files. Three rules hold throughout:
//!
//! 1. Nothing is ever overwritten. "Replace" sends the old item to the Trash first.
//! 2. A copy is built under a temporary name and renamed into place once complete, so a
//!    half-finished copy never looks like a finished one.
//! 3. Nothing the user had is permanently deleted. The one exception is the last step of a move to
//!    another drive, which removes each original only after its copy is safely written.

use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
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
    Copy {
        items: Vec<PathBuf>,
        dest: PathBuf,
        clash: Option<Clash>,
    },
    Move {
        items: Vec<PathBuf>,
        dest: PathBuf,
        clash: Option<Clash>,
    },
    Trash(Vec<PathBuf>),
    /// Takes items out of the Trash, back to where they were. The paths are inside the Trash.
    PutBack(Vec<PathBuf>),
    /// Deletes everything in the Trash for good. Only ever after asking.
    EmptyTrash,
    Rename {
        from: PathBuf,
        name: OsString,
    },
    RenameMany(Vec<(PathBuf, OsString)>),
    /// Unpacks these parts of an archive, or all of it into a folder of its own.
    Extract {
        archive: PathBuf,
        picks: Vec<PathBuf>,
        dest: PathBuf,
    },
    /// Puts everything into a new ZIP file called this.
    Compress {
        items: Vec<PathBuf>,
        dest: PathBuf,
        name: OsString,
    },
    NewFolder {
        dir: PathBuf,
        name: OsString,
    },
    NewFile {
        dir: PathBuf,
        name: OsString,
    },
    Undo(Record),
}

#[derive(Clone, Debug)]
pub enum Step {
    Created(PathBuf),
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    Trashed(trash::TrashItem),
    /// Just sent to the Trash from here. Becomes `Trashed` before the job ends.
    InTrash(PathBuf),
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
    /// This was an undo, so `record` holds only what couldn't be undone.
    pub undo: bool,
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
    /// Unfinished copies that couldn't be cleaned up.
    leftovers: Mutex<Vec<String>>,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    /// Cancels this job and everything queued behind it, for quitting.
    pub fn stop_all(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn check(&self) -> io::Result<()> {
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
                let out = if p.cancelled() {
                    Outcome { cancelled: true, ..Default::default() }
                } else {
                    // A bug in one job must not take the worker, and every later job, down with it.
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job, &p))).unwrap_or_else(|_| Outcome {
                        errors: vec!["Something went wrong inside Stowage. Please check the files you were working on.".into()],
                        ..Default::default()
                    })
                };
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
        Job::PutBack(items) => format!("{} {} back", verb("Putting", "Put"), what(items)),
        Job::EmptyTrash => verb("Emptying the Trash", "Emptied the Trash").into(),
        Job::Rename { from, name } => {
            format!("{} \u{201c}{}\u{201d} to \u{201c}{}\u{201d}", verb("Renaming", "Renamed"), name_of(from), name.to_string_lossy())
        }
        Job::RenameMany(items) => format!("{} {} items", verb("Renaming", "Renamed"), items.len()),
        Job::Extract { archive, picks, dest } => {
            let from = if picks.is_empty() { what(std::slice::from_ref(archive)) } else { format!("{} from {}", what(picks), name_of(archive)) };
            format!("{} {from} to {}", verb("Unpacking", "Unpacked"), name_of(dest))
        }
        Job::Compress { items, name, .. } => format!("{} {} into {}", verb("Compressing", "Compressed"), what(items), name.to_string_lossy()),
        Job::NewFolder { name, .. } => format!("{} folder \u{201c}{}\u{201d}", verb("Creating", "Created"), name.to_string_lossy()),
        Job::NewFile { name, .. } => format!("{} file \u{201c}{}\u{201d}", verb("Creating", "Created"), name.to_string_lossy()),
        Job::Undo(r) => format!("{}: {}", verb("Undoing", "Undone"), r.label),
    }
}

pub fn run(job: Job, p: &Progress) -> Outcome {
    let mut out = run_job(job, p);
    out.errors.append(&mut p.leftovers.lock().unwrap());
    out
}

fn run_job(job: Job, p: &Progress) -> Outcome {
    // Files put into the Trash need a note of where they came from, so they're never just moved there.
    let job = match job {
        Job::Move { items, dest, .. } if in_trash(&dest) => Job::Trash(items),
        j => j,
    };
    let mut out = Outcome { label: describe(&job, false), ..Default::default() };
    let mut steps = vec![];
    // The page with all drives isn't a folder.
    if let Job::Copy { dest: d, .. }
    | Job::Move { dest: d, .. }
    | Job::Extract { dest: d, .. }
    | Job::Compress { dest: d, .. }
    | Job::NewFolder { dir: d, .. }
    | Job::NewFile { dir: d, .. } = &job
        && d.is_relative()
    {
        out.errors.push("Open a drive or folder first. Files can't be kept here.".into());
        return out;
    }
    let barred = match &job {
        Job::Copy { dest: d, .. }
        | Job::Extract { dest: d, .. }
        | Job::Compress { dest: d, .. }
        | Job::NewFolder { dir: d, .. }
        | Job::NewFile { dir: d, .. }
        | Job::Rename { from: d, .. } => in_trash(d),
        Job::RenameMany(v) => v.iter().any(|(f, _)| in_trash(f)),
        _ => false,
    };
    if barred {
        out.errors.push("That can't be done in the Trash.".into());
        return out;
    }
    match job {
        Job::Copy { .. } | Job::Move { .. } => transfer(job, p, &mut steps, &mut out),
        Job::Trash(items) => {
            for item in items {
                if p.cancelled() {
                    out.cancelled = true;
                    break;
                }
                match to_trash(&item) {
                    Ok(full) => steps.push(Step::InTrash(full)),
                    Err(e) => out.errors.push(e),
                }
            }
        }
        Job::PutBack(items) => {
            for item in items {
                match back_from_trash(&item) {
                    Ok(to) => {
                        out.created.push(to.clone());
                        steps.push(Step::Created(to));
                    }
                    Err(e) => out.errors.push(e),
                }
            }
        }
        Job::EmptyTrash => match trash::os_limited::list() {
            Ok(all) => {
                for item in all {
                    if p.cancelled() {
                        out.cancelled = true;
                        break;
                    }
                    let name = item.name.to_string_lossy().into_owned();
                    if let Err(e) = trash::os_limited::purge_all([item]) {
                        out.errors.push(format!("\u{201c}{name}\u{201d} couldn't be deleted: {e}"));
                    }
                }
                let left = trash_dir().and_then(|t| fs::read_dir(t).ok()).map_or(0, Iterator::count);
                if left > 0 && out.errors.is_empty() && !out.cancelled {
                    // They may have been put there by mistake, so that's for the user to decide.
                    let s = if left == 1 { "1 item was" } else { &format!("{left} items were") };
                    out.errors.push(format!("{s} left in the Trash, with no note of where it came from."));
                }
            }
            Err(e) => out.errors.push(format!("The Trash couldn't be read: {e}")),
        },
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
        Job::RenameMany(items) => rename_many(items, p, &mut steps, &mut out),
        Job::Extract { archive, picks, dest } => extract(&archive, &picks, &dest, p, &mut steps, &mut out),
        Job::Compress { items, dest, name } => compress(&items, &dest, &name, p, &mut steps, &mut out),
        Job::NewFolder { dir, name } => create(&dir, &name, &mut out, &mut steps, |p| fs::create_dir(p)),
        Job::NewFile { dir, name } => {
            create(&dir, &name, &mut out, &mut steps, |p| OpenOptions::new().write(true).create_new(true).open(p).map(drop));
        }
        Job::Undo(record) => {
            undo(record, p, &mut out);
            return out;
        }
    }
    let steps = find_in_trash(steps, &mut out.errors);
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

/// Both paths lead to one and the same item.
pub fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::symlink_metadata(a), fs::symlink_metadata(b)), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Renames without ever replacing something at `to`.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match rename_plain(from, to) {
        // Some drives ignore case, so a file is in its own way when only that changes.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && from != to && from.parent() == to.parent() && same_file(from, to) => {
            let tmp = unfinished(from)?;
            rename_plain(from, &tmp)?;
            rename_plain(&tmp, to).or_else(|e| rename_plain(&tmp, from).and(Err(e)))
        }
        r => r,
    }
}

fn rename_plain(from: &Path, to: &Path) -> io::Result<()> {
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

/// Moves one item to the Trash. Returns where it really was.
fn to_trash(path: &Path) -> Result<PathBuf, String> {
    let full = real(path).map_err(|e| explain(path, &e))?;
    if !exists(&full) {
        return Err(explain(path, &io::ErrorKind::NotFound.into()));
    }
    if in_trash(path) || in_trash(&full) {
        return Err(format!("\u{201c}{}\u{201d} is already in the Trash.", name_of(path)));
    }
    trash::delete(&full).map_err(|e| format!("{} couldn't be moved to the Trash: {e}", name_of(path)))?;
    Ok(full)
}

/// The folder the user's Trash keeps things in.
pub fn trash_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("Trash/files"))
}

pub fn in_trash(p: &Path) -> bool {
    trash_dir().is_some_and(|t| p.starts_with(t))
}

/// Returns where it went.
fn back_from_trash(path: &Path) -> Result<PathBuf, String> {
    let name = name_of(path);
    let info = path.parent().and_then(Path::parent).map(|t| t.join("info"));
    let mut file = path.file_name().unwrap_or_default().to_owned();
    file.push(".trashinfo");
    let id = info.map(|i| i.join(file)).ok_or("That isn't in the Trash.")?;
    let all = trash::os_limited::list().map_err(|e| format!("The Trash couldn't be read: {e}"))?;
    let item = all.into_iter().find(|t| Path::new(&t.id) == id);
    let item = item.ok_or_else(|| format!("\u{201c}{name}\u{201d} has no note of where it came from. Copy or move it out instead."))?;
    let to = item.original_path();
    trash::os_limited::restore_all([item]).map_err(|e| match e {
        trash::Error::RestoreCollision { .. } => format!("\u{201c}{name}\u{201d} can't be put back because something with that name is there now."),
        e => format!("\u{201c}{name}\u{201d} couldn't be put back: {e}"),
    })?;
    Ok(to)
}

/// The newest Trash entry for each place. Older ones with the same name may still be in there.
fn newest_in_trash() -> HashMap<PathBuf, trash::TrashItem> {
    let written = |t: &trash::TrashItem| fs::metadata(&t.id).and_then(|m| m.modified()).ok();
    let mut newest: HashMap<PathBuf, (Option<std::time::SystemTime>, trash::TrashItem)> = HashMap::new();
    for t in trash::os_limited::list().unwrap_or_default() {
        let (path, when) = (t.original_path(), written(&t));
        if newest.get(&path).is_none_or(|(w, _)| when > *w) {
            newest.insert(path, (when, t));
        }
    }
    newest.into_iter().map(|(p, (_, t))| (p, t)).collect()
}

/// Looks up the Trash entries Undo needs. Once per job, because it reads the whole Trash.
fn find_in_trash(steps: Vec<Step>, errors: &mut Vec<String>) -> Vec<Step> {
    if !steps.iter().any(|s| matches!(s, Step::InTrash(_))) {
        return steps;
    }
    let mut found = newest_in_trash();
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::InTrash(path) => match found.remove(&path) {
                Some(t) => Some(Step::Trashed(t)),
                None => {
                    errors.push(format!("{} is in the Trash, but it can only be restored from there, not with Undo.", name_of(&path)));
                    None
                }
            },
            s => Some(s),
        })
        .collect()
}

fn undo(record: Record, p: &Progress, out: &mut Outcome) {
    out.undo = true;
    let mut left = vec![];
    for step in record.steps.into_iter().rev() {
        if p.cancelled() {
            out.cancelled = true;
            left.push(step);
            continue;
        }
        // Whether trying again later could work, along with the problem.
        let result: Result<(), (bool, String)> = match &step {
            // Even undoing a copy goes to the Trash, in case it was edited since.
            Step::Created(path) => to_trash(path).map(drop).map_err(|e| (exists(path), e)),
            Step::Moved { from, to } => move_one(to, from, p).map_err(|e| (!e.placed && exists(to), explain(from, &e.error))),
            Step::Trashed(item) => trash::os_limited::restore_all([item.clone()]).map_err(|e| {
                let name = item.name.to_string_lossy();
                let text = match e {
                    trash::Error::RestoreCollision { .. } => {
                        format!("\u{201c}{name}\u{201d} can't be restored because something with that name is there now.")
                    }
                    e => format!("\u{201c}{name}\u{201d} couldn't be restored from the Trash: {e}"),
                };
                (exists(Path::new(&item.id)), text)
            }),
            Step::InTrash(_) => Ok(()),
        };
        if let Err((again, e)) = result {
            out.errors.push(e);
            if again {
                left.push(step);
            }
        }
    }
    if !left.is_empty() {
        left.reverse();
        out.record = Some(Record { label: record.label, steps: left });
    }
}

/// Renames many at once. Nothing is touched unless every new name is usable, and names can be swapped.
fn rename_many(items: Vec<(PathBuf, OsString)>, p: &Progress, steps: &mut Vec<Step>, out: &mut Outcome) {
    for ((from, _), problem) in items.iter().zip(crate::rename::problems(&items)) {
        if let Some(problem) = problem {
            out.errors.push(format!("\u{201c}{}\u{201d} wasn't renamed: the new name {problem}.", name_of(from)));
        }
    }
    if !out.errors.is_empty() {
        out.errors.push("Nothing was renamed.".into());
        return;
    }
    // One folder at a time, the deepest first, or renaming a folder would lose what's inside it.
    let mut folders: HashMap<PathBuf, Vec<(PathBuf, PathBuf)>> = HashMap::new();
    for (from, name) in items {
        let to = from.with_file_name(name);
        if from != to {
            folders.entry(from.parent().unwrap_or(Path::new("/")).into()).or_default().push((from, to));
        }
    }
    let mut folders: Vec<_> = folders.into_iter().collect();
    folders.sort_by_key(|(d, _)| std::cmp::Reverse(d.components().count()));
    for (_, mut list) in folders {
        if p.cancelled() {
            out.cancelled = true;
            return;
        }
        let sources: BTreeSet<PathBuf> = list.iter().map(|(f, _)| f.clone()).collect();
        // Anything whose new name is still in use steps aside first.
        let aside = list.iter().any(|(_, to)| sources.contains(to));
        let mut waiting = vec![];
        if aside {
            for (from, _) in &mut list {
                match unfinished(from).and_then(|tmp| rename_new(from, &tmp).map(|()| tmp)) {
                    Ok(tmp) => {
                        steps.push(Step::Moved { from: from.clone(), to: tmp.clone() });
                        waiting.push(std::mem::replace(from, tmp));
                    }
                    Err(e) => {
                        out.errors.push(explain(from, &e));
                        put_back(&waiting, steps, out);
                        return;
                    }
                }
            }
        }
        for (from, to) in list {
            match rename_new(&from, &to) {
                Ok(()) => {
                    out.created.push(to.clone());
                    steps.push(Step::Moved { from, to });
                }
                Err(e) => {
                    out.errors.push(explain(&to, &e));
                    put_back(&waiting, steps, out);
                    return;
                }
            }
        }
    }
}

/// Gives items that stepped aside their old names again.
fn put_back(waiting: &[PathBuf], steps: &mut Vec<Step>, out: &mut Outcome) {
    for old in waiting.iter().rev() {
        let Some(i) = steps.iter().rposition(|s| matches!(s, Step::Moved { from, .. } if from == old)) else { continue };
        let Step::Moved { to: tmp, .. } = steps[i].clone() else { continue };
        // Already has its new name.
        if steps.iter().any(|s| matches!(s, Step::Moved { from, .. } if *from == tmp)) {
            continue;
        }
        match rename_new(&tmp, old) {
            Ok(()) => {
                steps.remove(i);
            }
            Err(e) => out.errors.push(format!("{} is now called {}: {e}", name_of(old), name_of(&tmp))),
        }
    }
}

fn extract(archive: &Path, picks: &[PathBuf], dest: &Path, p: &Progress, steps: &mut Vec<Step>, out: &mut Outcome) {
    let mut work = || -> io::Result<()> {
        let dest = fs::canonicalize(dest)?;
        let tmp = unfinished(&dest.join("x"))?;
        fs::create_dir(&tmp)?;
        let result = crate::archive::unpack(archive, picks, &tmp, p).and_then(|left_out| {
            out.errors.extend(left_out);
            let mut ready = vec![];
            if picks.is_empty() {
                let top: Vec<PathBuf> = fs::read_dir(&tmp)?.map(|e| Ok(e?.path())).collect::<io::Result<_>>()?;
                match &top[..] {
                    [] if out.errors.is_empty() => return Err(io::Error::other("there's nothing in it")),
                    [] => return Ok(()),
                    // Already in one folder, so another around it would only be in the way.
                    [one] => ready.push((one.clone(), one.file_name().unwrap().to_owned())),
                    _ => {
                        let name = name_of(archive);
                        ready.push((tmp.clone(), crate::archive::stem(&name).unwrap_or(&name).into()));
                    }
                }
            } else {
                let all: BTreeSet<&Path> = picks.iter().map(PathBuf::as_path).collect();
                let inside = |p: &Path| p.ancestors().skip(1).any(|a| all.contains(a));
                for pick in picks.iter().filter(|p| exists(&tmp.join(p)) && !inside(p)) {
                    ready.push((tmp.join(pick), pick.file_name().unwrap_or_default().into()));
                }
            }
            for (from, name) in ready {
                let to = place(&from, &dest, &name)?;
                out.created.push(to.clone());
                steps.push(Step::Created(to));
            }
            Ok(())
        });
        discard(&tmp, p);
        result
    };
    match work() {
        Err(_) if p.cancelled() => out.cancelled = true,
        Err(e) => out.errors.push(format!("{} couldn't be unpacked: {}", name_of(archive), reason(&e))),
        Ok(()) => {}
    }
}

/// Moves something finished into `dest` under this name, or the next free one like it.
fn place(from: &Path, dest: &Path, name: &OsStr) -> io::Result<PathBuf> {
    let meta = fs::symlink_metadata(from)?;
    // A read-only folder can't be moved to another one, so unlock it for a moment.
    let locked = meta.is_dir() && meta.mode() & 0o200 == 0;
    if locked {
        fs::set_permissions(from, fs::Permissions::from_mode(0o700))?;
    }
    let mut to = dest.join(name);
    loop {
        match rename_new(from, &to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => to = free_name(dest, name, meta.is_dir())?,
            Err(e) => return Err(e),
            Ok(()) => break,
        }
    }
    if locked {
        let _ = fs::set_permissions(&to, meta.permissions());
    }
    Ok(to)
}

fn compress(items: &[PathBuf], dest: &Path, name: &OsStr, p: &Progress, steps: &mut Vec<Step>, out: &mut Outcome) {
    p.total.store(items.iter().map(|i| tree_size(i, p)).sum(), Ordering::Relaxed);
    let mut work = || -> io::Result<()> {
        let dest = fs::canonicalize(dest)?;
        let tmp = unfinished(&dest.join("x"))?;
        let result = crate::archive::pack(items, &tmp, p).and_then(|left_out| {
            out.errors.extend(left_out);
            place(&tmp, &dest, name)
        });
        if result.is_err() {
            discard(&tmp, p);
        }
        let to = result?;
        out.created.push(to.clone());
        steps.push(Step::Created(to));
        Ok(())
    };
    match work() {
        Err(_) if p.cancelled() => out.cancelled = true,
        Err(e) => out.errors.push(format!("{} couldn't be made: {}", name.to_string_lossy(), reason(&e))),
        Ok(()) => {}
    }
}

fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::StorageFull => "there isn't enough room on the drive".into(),
        io::ErrorKind::PermissionDenied => "you don't have permission".into(),
        _ => e.to_string(),
    }
}

/// "photo.jpg" -> "photo (2).jpg", the first one that's free.
fn free_name(dir: &Path, name: &OsStr, is_dir: bool) -> io::Result<PathBuf> {
    const LONGEST: usize = 255;
    let (stem, ext) = match (is_dir, Path::new(name).extension(), Path::new(name).file_stem()) {
        (false, Some(e), Some(s)) => (s.as_bytes(), [b".", e.as_bytes()].concat()),
        _ => (name.as_bytes(), vec![]),
    };
    for n in 2u64.. {
        let tail = [format!(" ({n})").as_bytes(), &ext].concat();
        let mut keep = stem.len().min(LONGEST.saturating_sub(tail.len()));
        // Don't cut a character in half.
        while keep < stem.len() && keep > 0 && stem[keep] & 0xc0 == 0x80 {
            keep -= 1;
        }
        let path = dir.join(OsStr::from_bytes(&[&stem[..keep], &tail].concat()));
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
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
        let mut rename = here;
        if !here && let Ok(old) = fs::symlink_metadata(&target) {
            match clash {
                Some(Clash::Skip) => continue,
                Some(Clash::KeepBoth) => rename = true,
                // Two items of the same name in one go: replacing would undo what was just done.
                Some(Clash::Replace) if out.created.contains(&target) => rename = true,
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
        if rename {
            match free_name(&dest, target.file_name().unwrap_or_default(), meta.is_dir()) {
                Ok(t) => target = t,
                Err(e) => {
                    out.errors.push(explain(&src, &e));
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
            Ok(t) => old = Some(t),
            Err(e) => {
                ready.iter().for_each(|r| discard(r, p));
                return Err(e);
            }
        }
    }
    let result = match &ready {
        Some(tmp) => rename_new(tmp, target).inspect_err(|_| discard(tmp, p)).map_err(MoveError::from),
        None => move_one(src, target, p),
    };
    match result {
        Ok(()) => {
            steps.extend(old.map(Step::InTrash));
            steps.push(if moving { Step::Moved { from: src.into(), to: target.into() } } else { Step::Created(target.into()) });
            Ok(())
        }
        Err(MoveError { error, placed: false, .. }) => {
            // Nothing arrived, so whatever is at the target now isn't ours. Bring the old item back.
            if let Some(path) = old
                && newest_in_trash().remove(&path).is_none_or(|t| trash::os_limited::restore_all([t]).is_err())
            {
                steps.push(Step::InTrash(path));
            }
            Err(explain(src, &error))
        }
        Err(MoveError { error, untouched, .. }) => {
            // The copy arrived but the original is still there, at least in part. Undo may only
            // take the copy away if the original is complete.
            if untouched {
                steps.extend(old.map(Step::InTrash));
                steps.push(Step::Created(target.into()));
            }
            Err(explain(src, &error))
        }
    }
}

struct MoveError {
    error: io::Error,
    /// The item made it to its new place, and only removing the original failed.
    placed: bool,
    /// The original is still complete.
    untouched: bool,
}

impl From<io::Error> for MoveError {
    fn from(error: io::Error) -> Self {
        MoveError { error, placed: false, untouched: true }
    }
}

fn move_one(src: &Path, target: &Path, p: &Progress) -> Result<(), MoveError> {
    match rename_new(src, target) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
        other => return other.map_err(MoveError::from),
    }
    p.total.fetch_add(tree_size(src, p), Ordering::Relaxed);
    let (tmp, copied) = stage(src, target, true, p)?;
    if let Err(e) = rename_new(&tmp, target) {
        discard(&tmp, p);
        return Err(e.into());
    }
    let wrap = |e: io::Error| io::Error::other(format!("copied, but the original couldn't be removed completely ({e})"));
    // The new names have to be on the disk as well as the contents before any original goes.
    let safe = File::open(target.parent().unwrap_or(target)).and_then(|d| Ok(rustix::fs::syncfs(&d)?));
    if let Err(e) = safe {
        return Err(MoveError { error: wrap(e), placed: true, untouched: true });
    }
    match remove_copied(copied) {
        (_, None) => Ok(()),
        (removed, Some(e)) => Err(MoveError { error: wrap(e), placed: true, untouched: removed == 0 }),
    }
}

/// An original and what it looked like when it was copied.
type Copied = Vec<(PathBuf, Metadata)>;

/// Removes exactly what was copied. Anything added or changed in the meantime stays.
/// Returns how many were removed and the first problem.
fn remove_copied(copied: Copied) -> (usize, Option<io::Error>) {
    let (mut removed, mut first) = (0, None);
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
        match result {
            Ok(()) => removed += 1,
            Err(e) => drop(first.get_or_insert(e)),
        }
    }
    (removed, first)
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.ino() == b.ino() && a.dev() == b.dev() && a.len() == b.len() && a.mtime() == b.mtime() && a.mtime_nsec() == b.mtime_nsec()
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A free temporary name next to `target`.
fn unfinished(target: &Path) -> io::Result<PathBuf> {
    let tmp = target.with_file_name(format!(".stowage-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    if exists(&tmp) { Err(io::ErrorKind::AlreadyExists.into()) } else { Ok(tmp) }
}

/// Copies `src` next to `target` under a temporary name.
fn stage(src: &Path, target: &Path, moving: bool, p: &Progress) -> io::Result<(PathBuf, Copied)> {
    let tmp = unfinished(target)?;
    let mut copied = vec![];
    let dev = fs::symlink_metadata(src)?.dev();
    match copy_tree(src, &tmp, moving.then_some(dev), &mut copied, p) {
        Ok(()) => Ok((tmp, copied)),
        Err(e) => {
            discard(&tmp, p);
            Err(e)
        }
    }
}

/// Removes our own unfinished copy, and says so if that fails.
fn discard(tmp: &Path, p: &Progress) {
    fn unlock(dir: &Path) {
        // Copied folders keep their read-only mode, which would stop them being emptied.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                unlock(&e.path());
            }
        }
    }
    let result = match fs::symlink_metadata(tmp) {
        Ok(m) if m.is_dir() => {
            unlock(tmp);
            fs::remove_dir_all(tmp)
        }
        Ok(_) => fs::remove_file(tmp),
        Err(_) => Ok(()),
    };
    if let Err(e) = result {
        p.leftovers.lock().unwrap().push(format!("An unfinished copy was left behind at {}: {e}", tmp.display()));
    }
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
