//! The programs installed on this computer: which ones open a file, and the extra actions they
//! add to file managers.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default)]
pub struct Program {
    /// Like `org.kde.gwenview.desktop`. Empty for actions.
    pub id: String,
    pub name: String,
    exec: String,
    file: PathBuf,
    terminal: bool,
    script: bool,
}

struct Extra {
    program: Program,
    types: Vec<String>,
    counts: Vec<usize>,
}

#[derive(Default)]
pub struct Programs {
    /// Everything that can be offered for opening files, by name.
    pub all: Vec<Program>,
    by_type: HashMap<String, Vec<String>>,
    extras: Vec<Extra>,
    /// Endings like `tar.gz`, and the type each one means.
    endings: HashMap<String, String>,
    names: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
    /// Icons for types that don't use their own name, and for whole families of types.
    icons: HashMap<String, String>,
    families: HashMap<String, String>,
    /// Types in words, as they're asked for.
    words: RefCell<HashMap<String, String>>,
}

pub type Section = HashMap<String, String>;

pub fn sections(text: &str) -> HashMap<String, Section> {
    let mut out: HashMap<String, Section> = HashMap::new();
    let mut now = String::new();
    for l in text.lines().map(str::trim) {
        if let Some(name) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            now = name.into();
        } else if !l.starts_with('#')
            && let Some((k, v)) = l.split_once('=')
        {
            out.entry(now.clone()).or_default().entry(k.trim().into()).or_insert_with(|| v.trim().into());
        }
    }
    out
}

pub fn list(s: Option<&String>) -> Vec<String> {
    s.map(|s| s.split([';', ',']).map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default()
}

/// The name in the user's language, if there is one.
fn local_name(s: &Section, langs: &[String]) -> Option<String> {
    langs.iter().find_map(|l| s.get(&format!("Name[{l}]"))).or_else(|| s.get("Name")).cloned()
}

fn langs() -> Vec<String> {
    let v = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    let full = v.split(['.', '@']).next().unwrap_or_default().to_string();
    let short = full.split('_').next().unwrap_or_default().to_string();
    vec![full, short]
}

pub fn data_dirs() -> Vec<PathBuf> {
    let more = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs::data_dir().into_iter().chain(more.split(':').map(PathBuf::from)).collect()
}

fn installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).exists();
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).exists()))
}

fn files_in(dir: &Path, deep: bool, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            if deep {
                files_in(&p, deep, out);
            }
        } else {
            out.push(p);
        }
    }
}

impl Programs {
    /// Reads a few hundred small files: not for the UI thread.
    pub fn load() -> Programs {
        let (mut p, langs, mut seen) = (Programs::default(), langs(), HashSet::new());
        for base in data_dirs() {
            let dir = base.join("applications");
            let mut files = vec![];
            files_in(&dir, true, &mut files);
            for f in files.into_iter().filter(|f| f.extension() == Some(OsStr::new("desktop"))) {
                let id = f.strip_prefix(&dir).unwrap_or(&f).to_string_lossy().replace('/', "-");
                // The user's own version of a program hides the system's, even to remove it.
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&f) else { continue };
                let all = sections(&text);
                let Some(s) = all.get("Desktop Entry") else { continue };
                let on = |k: &str| s.get(k).is_some_and(|v| v == "true");
                if on("Hidden") || s.get("Type").is_none_or(|t| t != "Application") || s.get("TryExec").is_some_and(|t| !installed(t)) {
                    continue;
                }
                let (Some(name), Some(exec)) = (local_name(s, &langs), s.get("Exec")) else { continue };
                for t in list(s.get("MimeType")) {
                    p.by_type.entry(t).or_default().push(id.clone());
                }
                // A hidden one can still be the default for a type, so keep it, but only if it takes files.
                if !on("NoDisplay") || exec.contains(['%']) {
                    p.all.push(Program { id, name, exec: exec.clone(), file: f, terminal: on("Terminal"), script: false });
                }
            }
            p.read_actions(&base, &langs);
            let read = |f: &str| std::fs::read_to_string(base.join("mime").join(f)).unwrap_or_default();
            for l in read("globs2").lines().filter(|l| !l.starts_with('#')) {
                let mut parts = l.splitn(4, ':');
                let (Some(_), Some(t), Some(glob)) = (parts.next(), parts.next(), parts.next()) else { continue };
                if let Some(end) = glob.strip_prefix("*.") {
                    p.endings.entry(end.to_lowercase()).or_insert_with(|| t.into());
                } else if !glob.contains(['*', '?', '[']) {
                    p.names.entry(glob.to_lowercase()).or_insert_with(|| t.into());
                }
            }
            for (a, b) in read("subclasses").lines().filter_map(|l| l.split_once(' ')) {
                p.parents.entry(a.into()).or_default().push(b.into());
            }
            for (file, into) in [("icons", &mut p.icons), ("generic-icons", &mut p.families)] {
                for (t, i) in read(file).lines().filter_map(|l| l.split_once(':')) {
                    into.entry(t.into()).or_insert_with(|| i.into());
                }
            }
        }
        p.read_choices();
        p.all.sort_by_key(|a| a.name.to_lowercase());
        p
    }

    /// The user's own choices go before what each program says about itself.
    fn read_choices(&mut self) {
        let mut files: Vec<PathBuf> = dirs::config_dir().into_iter().map(|d| d.join("mimeapps.list")).collect();
        files.extend(data_dirs().into_iter().map(|d| d.join("applications/mimeapps.list")));
        let mut first: HashMap<String, Vec<String>> = HashMap::new();
        for f in files {
            let all = sections(&std::fs::read_to_string(f).unwrap_or_default());
            for name in ["Default Applications", "Added Associations"] {
                for (t, v) in all.get(name).into_iter().flatten() {
                    first.entry(t.clone()).or_default().extend(list(Some(v)));
                }
            }
            for (t, v) in all.get("Removed Associations").into_iter().flatten() {
                let gone = list(Some(v));
                if let Some(have) = self.by_type.get_mut(t) {
                    have.retain(|h| !gone.contains(h));
                }
            }
        }
        for (t, mut v) in first {
            v.append(self.by_type.entry(t.clone()).or_default());
            self.by_type.insert(t, v);
        }
    }

    /// KDE's right-click actions and GNOME's scripts.
    fn read_actions(&mut self, base: &Path, langs: &[String]) {
        let mut files = vec![];
        files_in(&base.join("kio/servicemenus"), false, &mut files);
        for f in files {
            let all = sections(&std::fs::read_to_string(&f).unwrap_or_default());
            let Some(s) = all.get("Desktop Entry") else { continue };
            let mut types = list(s.get("MimeType"));
            types.extend(list(s.get("X-KDE-ServiceTypes")).into_iter().filter(|t| t.contains('/') && !t.starts_with("KonqPopupMenu")));
            let counts = list(s.get("X-KDE-RequiredNumberOfUrls")).iter().filter_map(|n| n.parse().ok()).collect::<Vec<_>>();
            for a in list(s.get("Actions")) {
                let Some(a) = all.get(&format!("Desktop Action {a}")) else { continue };
                let (Some(name), Some(exec)) = (local_name(a, langs), a.get("Exec")) else { continue };
                if a.get("TryExec").or_else(|| s.get("TryExec")).is_some_and(|t| !installed(t)) {
                    continue;
                }
                let program = Program { name, exec: exec.clone(), file: f.clone(), ..Default::default() };
                self.extras.push(Extra { program, types: types.clone(), counts: counts.clone() });
            }
        }
        let mut scripts = vec![];
        files_in(&base.join("nautilus/scripts"), true, &mut scripts);
        for f in scripts {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::metadata(&f).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                // The same action is often installed for both desktops.
                if !self.extras.iter().any(|e| e.program.name == name) {
                    self.extras.push(Extra {
                        program: Program { name, file: f, script: true, ..Default::default() },
                        types: vec!["all/all".into()],
                        counts: vec![],
                    });
                }
            }
        }
    }

    /// The file's type, going by its name alone. Reading it could wait on a slow drive.
    pub fn type_of(&self, name: &str, is_dir: bool) -> String {
        if is_dir {
            return "inode/directory".into();
        }
        let name = name.to_lowercase();
        if let Some(t) = self.names.get(&name) {
            return t.clone();
        }
        // The longest ending wins: `tar.gz` before `gz`.
        name.match_indices('.').find_map(|(i, _)| self.endings.get(&name[i + 1..])).cloned().unwrap_or_else(|| "application/octet-stream".into())
    }

    /// Names to look for in the icon theme, the best one first.
    pub fn icon(&self, kind: &str) -> String {
        let family = format!("{}-x-generic", kind.split('/').next().unwrap_or(kind));
        let family = self.families.get(kind).unwrap_or(&family);
        let own = kind.replace('/', "-");
        let named = self.icons.get(kind).map(|i| format!("{i} ")).unwrap_or_default();
        format!("{named}{own} {family} unknown")
    }

    /// A type in words, like "PNG image", in the user's language if the system knows it.
    pub fn describe(&self, kind: &str, ending: &str) -> String {
        if kind == "inode/directory" {
            return "Folder".into();
        }
        if kind == "application/octet-stream" {
            return if ending.is_empty() { "File".into() } else { format!("{} file", ending.to_uppercase()) };
        }
        if let Some(w) = self.words.borrow().get(kind) {
            return w.clone();
        }
        let text = data_dirs().iter().find_map(|d| std::fs::read_to_string(d.join(format!("mime/{kind}.xml"))).ok()).unwrap_or_default();
        let comment = |start: &str| text.split_once(start).and_then(|(_, r)| r.split_once("</comment>")).map(|(w, _)| w.to_string());
        let found = langs().iter().filter(|l| !l.is_empty()).find_map(|l| comment(&format!("<comment xml:lang=\"{l}\">")));
        let w = found.or_else(|| comment("<comment>")).unwrap_or_else(|| kind.into());
        let w = w.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'");
        let mut c = w.chars();
        let w = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
        self.words.borrow_mut().insert(kind.into(), w.clone());
        w
    }

    fn lineage(&self, t: &str) -> Vec<String> {
        let mut v = vec![t.to_string()];
        let mut i = 0;
        while i < v.len() && v.len() < 20 {
            let more: Vec<_> = self.parents.get(&v[i]).into_iter().flatten().filter(|p| !v.contains(p)).cloned().collect();
            v.extend(more);
            i += 1;
        }
        if t.starts_with("text/") && !v.iter().any(|x| x == "text/plain") {
            v.push("text/plain".into());
        }
        v
    }

    /// Programs that open this type, the usual one first.
    pub fn for_type(&self, t: &str) -> Vec<&Program> {
        let mut seen = HashSet::new();
        self.lineage(t)
            .iter()
            .filter_map(|t| self.by_type.get(t))
            .flatten()
            .filter(|id| seen.insert((*id).clone()))
            .filter_map(|id| self.all.iter().find(|p| p.id == *id))
            .collect()
    }

    /// Extra actions that fit every one of these types.
    pub fn actions(&self, types: &[String]) -> Vec<&Program> {
        let fits = |pattern: &str, t: &str| match pattern {
            "all/all" | "all/*" | "*/*" => true,
            "all/allfiles" | "application/octet-stream" => t != "inode/directory",
            p if p.ends_with("/*") => t.starts_with(&p[..p.len() - 1]),
            p => self.lineage(t).iter().any(|t| t == p),
        };
        self.extras
            .iter()
            .filter(|e| e.counts.is_empty() || e.counts.contains(&types.len()))
            .filter(|e| !types.is_empty() && types.iter().all(|t| e.types.iter().any(|p| fits(p, t))))
            .map(|e| &e.program)
            .collect()
    }
}

/// Splits a command the way desktop files quote it.
pub fn words(s: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' => word.extend(it.next()),
            ' ' if !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The commands to run. A program that takes one file at a time is started once for each.
fn commands(p: &Program, files: &[PathBuf]) -> Vec<Vec<OsString>> {
    let parts = words(&p.exec);
    let single = parts.iter().any(|w| w.contains("%f") || w.contains("%u"));
    let takes = single || parts.iter().any(|w| w == "%F" || w == "%U");
    let one = |files: &[PathBuf]| {
        let mut out: Vec<OsString> = vec![];
        for w in &parts {
            match &w[..] {
                "%F" | "%U" | "%f" | "%u" => out.extend(files.iter().map(|f| f.clone().into_os_string())),
                "%i" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
                w => {
                    let mut s = OsString::new();
                    let mut rest = w;
                    while let Some(i) = rest.find('%') {
                        s.push(&rest[..i]);
                        match rest[i + 1..].chars().next() {
                            Some('f' | 'u') => s.push(files.first().map_or(OsStr::new(""), |f| f.as_os_str())),
                            Some('c') => s.push(&p.name),
                            Some('k') => s.push(&p.file),
                            Some('%') => s.push("%"),
                            _ => {}
                        }
                        rest = &rest[(i + 1 + rest[i + 1..].chars().next().map_or(0, char::len_utf8)).min(rest.len())..];
                    }
                    s.push(rest);
                    out.push(s);
                }
            }
        }
        if !takes {
            out.extend(files.iter().map(|f| f.clone().into_os_string()));
        }
        out
    };
    if single && files.len() > 1 { files.iter().map(|f| one(std::slice::from_ref(f))).collect() } else { vec![one(files)] }
}

/// Programs that make thumbnails, with the types each one handles.
pub fn thumbnailers() -> Vec<(String, Vec<String>)> {
    let mut files = vec![];
    data_dirs().iter().for_each(|d| files_in(&d.join("thumbnailers"), false, &mut files));
    files
        .iter()
        .filter_map(|f| {
            let all = sections(&std::fs::read_to_string(f).ok()?);
            let s = all.get("Thumbnailer Entry")?;
            let ready = s.get("TryExec").is_none_or(|t| installed(t));
            ready.then(|| Some((s.get("Exec")?.clone(), list(s.get("MimeType"))))).flatten()
        })
        .collect()
}

/// Starts a program on its own, so it stays open when Stowage closes.
pub fn start(command: &[OsString], dir: Option<&Path>, env: &[(&str, OsString)]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let (first, rest) = command.split_first().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut c = Command::new(first);
    c.args(rest).envs(env.iter().cloned()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    if let Some(d) = dir.filter(|d| d.is_dir()) {
        c.current_dir(d);
    }
    let mut child = c.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn launch(p: &Program, files: &[PathBuf]) -> Result<(), String> {
    let dir = files.first().and_then(|f| f.parent());
    let run = |c: &[OsString], env: &[(&str, OsString)]| start(c, dir, env).map_err(|e| format!("{} couldn't be started: {e}", p.name));
    if p.script {
        let mut c = vec![p.file.clone().into_os_string()];
        c.extend(files.iter().filter_map(|f| f.file_name()).map(OsString::from));
        let mut list = OsString::new();
        for f in files {
            list.push(f);
            list.push("\n");
        }
        return run(&c, &[("NAUTILUS_SCRIPT_SELECTED_FILE_PATHS", list)]);
    }
    for mut c in commands(p, files) {
        if p.terminal {
            let t = terminal().ok_or("No terminal was found. Set the TERMINAL environment variable to the one you use.")?;
            let hold = if matches!(&t[..], "gnome-terminal" | "ptyxis" | "kgx") {
                "--"
            } else if t == "xfce4-terminal" {
                "-x"
            } else {
                "-e"
            };
            c.splice(0..0, [t.into(), hold.into()]);
        }
        run(&c, &[])?;
    }
    Ok(())
}

pub fn terminal() -> Option<String> {
    let known = ["konsole", "gnome-terminal", "ptyxis", "kgx", "ghostty", "kitty", "alacritty", "foot", "wezterm", "xfce4-terminal", "xterm"];
    std::env::var("TERMINAL").ok().into_iter().chain(known.map(String::from)).find(|t| !t.is_empty() && installed(t))
}

/// Makes `id` the program that opens this type from now on, everywhere.
pub fn set_default(id: &str, t: &str) -> Result<(), String> {
    match Command::new("xdg-mime").args(["default", id, t]).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => Err(format!("xdg-mime couldn't be started: {e}")),
    }
}

const FOLDERS: &str = "inode/directory";

/// What opens folders now, if that isn't Stowage.
pub fn folder_program() -> Option<String> {
    let o = Command::new("xdg-mime").args(["query", "default", FOLDERS]).output().ok()?;
    let id = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!id.is_empty() && id != "stowage.desktop").then_some(id)
}

fn service_file() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("dbus-1/services/org.freedesktop.FileManager1.service"))
}

/// The session only notices new services when it's told to look.
fn reload_services() {
    let call =
        || zbus::blocking::Connection::session()?.call_method(Some("org.freedesktop.DBus"), "/", Some("org.freedesktop.DBus"), "ReloadConfig", &());
    let _: zbus::Result<_> = call();
}

/// This program's file. Once it's been replaced by an update, the system puts " (deleted)" after it.
pub fn own_file() -> std::io::Result<PathBuf> {
    let p = std::env::current_exe()?;
    let new = p.to_str().and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from).filter(|n| n.is_file());
    Ok(new.unwrap_or(p))
}

fn ours(service: &Path) -> bool {
    std::fs::read_to_string(service).is_ok_and(|t| t.contains("stowage") && t.contains("--service"))
}

/// Adds Stowage to the app menu, and makes it the program that opens folders and answers
/// "show in folder" from other programs.
pub fn become_default() -> Result<(), String> {
    let data = dirs::data_dir().ok_or("there's no home folder")?;
    let exe = own_file().map_err(|e| e.to_string())?;
    let exe = exe.to_str().filter(|e| !e.contains(['"', '\\', '`', '$', '%', '\n'])).ok_or("the program is in a folder with an unusual name")?;
    // Only in quotes if it has to be: xdg-mime passes over programs that are.
    let plain = exe.chars().all(|c| c.is_alphanumeric() || "/._-+".contains(c));
    let exe = if plain { exe.to_string() } else { format!("\"{exe}\"") };
    let entry = include_str!("../packaging/stowage.desktop").replace("Exec=stowage", &format!("Exec={exe}"));
    let write = |p: PathBuf, b: &[u8]| std::fs::create_dir_all(p.parent().unwrap()).and_then(|()| std::fs::write(p, b)).map_err(|e| e.to_string());
    write(data.join("icons/hicolor/256x256/apps/stowage.png"), include_bytes!("../assets/stowage.png"))?;
    write(data.join("applications/stowage.desktop"), entry.as_bytes())?;
    set_default("stowage.desktop", FOLDERS)?;
    let service = format!("[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={exe} --service\n");
    let file = service_file().ok_or("there's no home folder")?;
    if file.exists() && !ours(&file) {
        std::fs::rename(&file, file.with_extension("before-stowage")).map_err(|e| e.to_string())?;
    }
    write(file, service.as_bytes())?;
    reload_services();
    Ok(())
}

/// Hands folders back to the program that opened them before.
pub fn give_back(previous: &str) -> Result<(), String> {
    set_default(previous, FOLDERS)?;
    if let Some(f) = service_file().filter(|f| ours(f)) {
        let old = f.with_extension("before-stowage");
        if old.exists() { std::fs::rename(old, f) } else { std::fs::remove_file(f) }.map_err(|e| e.to_string())?;
    }
    reload_services();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(exec: &str) -> Program {
        Program { name: "App".into(), exec: exec.into(), file: "/a.desktop".into(), ..Default::default() }
    }

    #[test]
    fn commands_follow_the_desktop_rules() {
        let f = |v: &[&str]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let go = |e: &str, files: &[&str]| commands(&program(e), &f(files));
        assert_eq!(go("view %U", &["/a b", "/c"]), [["view", "/a b", "/c"]]);
        assert_eq!(go("view --file=%f", &["/a", "/b"]), [["view", "--file=/a"], ["view", "--file=/b"]]);
        assert_eq!(go("\"/opt/my app/x\" %i %c 100%%", &["/a"]), [["/opt/my app/x", "App", "100%", "/a"]]);
        assert_eq!(go("sh -c \"echo \\\"\\$1\\\"\" x %f", &["/a;rm"]), [["sh", "-c", "echo \"$1\"", "x", "/a;rm"]]);
    }

    #[test]
    fn programs_and_actions_fit_the_type() {
        let mut p = Programs::default();
        p.endings.extend([
            ("tar.gz".into(), "application/x-tar-gz".into()),
            ("gz".into(), "application/gzip".into()),
            ("rs".into(), "text/rust".into()),
        ]);
        p.by_type.extend([("text/plain".into(), vec!["edit".into()]), ("text/rust".into(), vec!["ide".into(), "edit".into()])]);
        p.all = ["edit", "ide"].map(|i| Program { id: i.into(), ..Default::default() }).into();
        assert_eq!(
            [p.type_of("a.TAR.gz", false), p.type_of("a.gz", false), p.type_of("x.rs", true)],
            ["application/x-tar-gz", "application/gzip", "inode/directory"]
        );
        assert_eq!(p.for_type("text/rust").iter().map(|p| &*p.id).collect::<Vec<_>>(), ["ide", "edit"]);
        let x = |t: &str, n: &[usize]| Extra { program: program(t), types: vec![t.into()], counts: n.into() };
        p.extras = vec![x("image/*", &[]), x("all/allfiles", &[1]), x("inode/directory", &[])];
        let names = |t: &[&str]| p.actions(&t.iter().map(|t| t.to_string()).collect::<Vec<_>>()).iter().map(|p| p.exec.clone()).collect::<Vec<_>>();
        assert_eq!(names(&["image/png"]), ["image/*", "all/allfiles"]);
        assert_eq!(names(&["image/png", "image/gif"]), ["image/*"]);
        assert_eq!(names(&["inode/directory"]), ["inode/directory"]);
    }
}
