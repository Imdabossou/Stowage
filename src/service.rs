//! Answers "show in folder" from browsers and other programs, the way Dolphin and others do.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Manager {
    used: Arc<Mutex<Instant>>,
}

impl Manager {
    fn open(&self, uris: &[String], select: bool) {
        *self.used.lock().unwrap() = Instant::now();
        let paths: Vec<PathBuf> = crate::clipboard::paths_in(&uris.join("\n")).unwrap_or_default();
        let Some(exe) = crate::desktop::own_file().ok().filter(|_| !paths.is_empty()) else { return };
        let mut c: Vec<OsString> = vec![exe.into()];
        c.extend(select.then(|| "--select".into()));
        c.extend(paths.into_iter().map(OsString::from));
        let _ = crate::desktop::start(&c, None, &[]);
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl Manager {
    fn show_folders(&self, uris: Vec<String>, _startup_id: String) {
        self.open(&uris, false);
    }

    fn show_items(&self, uris: Vec<String>, _startup_id: String) {
        self.open(&uris, true);
    }

    fn show_item_properties(&self, uris: Vec<String>, _startup_id: String) {
        self.open(&uris, true);
    }
}

/// Started by the desktop when a program asks, and gone again a minute after the last request.
pub fn run() -> zbus::Result<()> {
    let used = Arc::new(Mutex::new(Instant::now()));
    let _bus = zbus::blocking::connection::Builder::session()?
        .serve_at("/org/freedesktop/FileManager1", Manager { used: used.clone() })?
        .name("org.freedesktop.FileManager1")?
        .build()?;
    while used.lock().unwrap().elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_secs(5));
    }
    Ok(())
}
