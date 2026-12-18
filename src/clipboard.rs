//! Copying files to and from other programs. They expect more than text: a list of file addresses,
//! plus a mark that says whether the files were cut.

use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

const GNOME: &str = "x-special/gnome-copied-files";
pub const URIS: &str = "text/uri-list";
const KDE_CUT: &str = "application/x-kde-cutselection";
/// Nobody copies this much on purpose, and another program decides how much it sends.
const MOST: u64 = 16 << 20;

/// Files copied in another program arrive as `file://` addresses or plain paths, one per line.
pub fn paths_in(text: &str) -> Option<Vec<PathBuf>> {
    let v: Option<Vec<PathBuf>> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix("file://") {
            Some(rest) => rest.find('/').map(|i| decode(&rest[i..])),
            None => l.starts_with('/').then(|| l.into()),
        })
        .collect();
    v.filter(|v| !v.is_empty())
}

fn decode(s: &str) -> PathBuf {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    std::ffi::OsString::from_vec(out).into()
}

/// Written the way GTK and Qt do it, because thumbnails are looked up by this.
pub fn uri(p: &Path) -> String {
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

pub fn uri_list(files: &[PathBuf]) -> String {
    files.iter().map(|f| uri(f) + "\r\n").collect()
}

/// Every form the files are offered in, the richest first.
fn forms(files: &[PathBuf], cut: bool) -> Vec<(&'static str, Vec<u8>)> {
    let uris: Vec<_> = files.iter().map(|f| uri(f)).collect();
    let text = files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n");
    vec![
        (GNOME, format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n")).into_bytes()),
        (URIS, uri_list(files).into_bytes()),
        (KDE_CUT, if cut { b"1".to_vec() } else { b"0".to_vec() }),
        ("text/plain;charset=utf-8", text.clone().into_bytes()),
        ("UTF8_STRING", text.clone().into_bytes()),
        ("text/plain", text.into_bytes()),
    ]
}

/// The files, and whether they were cut. `get` fetches one form of what's on the clipboard.
fn understand(mut get: impl FnMut(&str) -> Option<Vec<u8>>) -> Option<(Vec<PathBuf>, bool)> {
    if let Some(b) = get(GNOME) {
        let s = String::from_utf8_lossy(&b).into_owned();
        let (verb, rest) = s.split_once('\n').unwrap_or(("", ""));
        if let Some(files) = paths_in(rest) {
            return Some((files, verb.trim() == "cut"));
        }
    }
    let files = paths_in(&String::from_utf8_lossy(&get(URIS)?))?;
    Some((files, get(KDE_CUT).is_some_and(|b| b.starts_with(b"1"))))
}

fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Keeps offering the files until something else is copied. Waits for the display: not for the UI thread.
pub fn copy(files: &[PathBuf], cut: bool) -> Result<(), String> {
    let forms = forms(files, cut);
    if wayland() {
        use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
        let sources =
            forms.iter().map(|(m, b)| MimeSource { source: Source::Bytes(b.clone().into()), mime_type: MimeType::Specific((*m).into()) }).collect();
        let mut o = Options::new();
        o.omit_additional_text_mime_types(true);
        if o.copy_multi(sources).is_ok() {
            return Ok(());
        }
    }
    x11::copy(forms).map_err(|e| e.to_string())
}

/// What's on the clipboard, if it's files. Waits for the other program: not for the UI thread.
pub fn paste() -> Option<(Vec<PathBuf>, bool)> {
    if wayland() {
        use wl_clipboard_rs::paste::{ClipboardType, Error, MimeType, Seat, get_contents, get_mime_types};
        let types = get_mime_types(ClipboardType::Regular, Seat::Unspecified);
        match types {
            Ok(types) => {
                return understand(|m| {
                    if !types.contains(m) {
                        return None;
                    }
                    let (pipe, _) = get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Specific(m)).ok()?;
                    read_some(pipe)
                });
            }
            Err(Error::ClipboardEmpty | Error::NoMimeType) => return None,
            Err(_) => {}
        }
    }
    x11::paste().ok().flatten()
}

pub fn clear() {
    if wayland() && wl_clipboard_rs::copy::clear(wl_clipboard_rs::copy::ClipboardType::Regular, wl_clipboard_rs::copy::Seat::All).is_ok() {
        return;
    }
    let _ = x11::clear();
}

/// Reads what another program sends, without trusting it to stop or to ever answer.
pub fn read_some(pipe: impl Read + Send + 'static) -> Option<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut b = vec![];
        let _ = tx.send(pipe.take(MOST).read_to_end(&mut b).map(|_| b));
    });
    rx.recv_timeout(Duration::from_secs(3)).ok()?.ok()
}

mod x11 {
    use super::*;
    use std::time::Instant;
    use x11rb::connection::{Connection, RequestConnection};
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::*;
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    type Error = Box<dyn std::error::Error>;

    fn open() -> Result<(RustConnection, Window), Error> {
        let (c, screen) = x11rb::connect(None)?;
        let w = c.generate_id()?;
        let root = c.setup().roots[screen].root;
        let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        c.create_window(0, w, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &aux)?;
        Ok((c, w))
    }

    fn atom(c: &RustConnection, name: &str) -> Result<Atom, Error> {
        Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    pub fn copy(forms: Vec<(&'static str, Vec<u8>)>) -> Result<(), Error> {
        let (c, w) = open()?;
        let (clipboard, targets) = (atom(&c, "CLIPBOARD")?, atom(&c, "TARGETS")?);
        let forms: Vec<(Atom, Vec<u8>)> = forms.into_iter().map(|(m, b)| Ok((atom(&c, m)?, b))).collect::<Result<_, Error>>()?;
        c.set_selection_owner(w, clipboard, x11rb::CURRENT_TIME)?;
        if c.get_selection_owner(clipboard)?.reply()?.owner != w {
            return Err(io::Error::other("the clipboard is in use").into());
        }
        std::thread::spawn(move || {
            let serve = || -> Result<(), Error> {
                loop {
                    match c.wait_for_event()? {
                        Event::SelectionClear(e) if e.selection == clipboard => return Ok(()),
                        Event::SelectionRequest(r) => {
                            let place = if r.property == x11rb::NONE { r.target } else { r.property };
                            let mut sent = x11rb::NONE;
                            if r.target == targets {
                                let list: Vec<Atom> = std::iter::once(targets).chain(forms.iter().map(|f| f.0)).collect();
                                c.change_property32(PropMode::REPLACE, r.requestor, place, AtomEnum::ATOM, &list)?;
                                sent = place;
                            } else if let Some((m, b)) = forms.iter().find(|f| f.0 == r.target)
                                && b.len() + 64 < c.maximum_request_bytes()
                            {
                                c.change_property8(PropMode::REPLACE, r.requestor, place, *m, b)?;
                                sent = place;
                            }
                            let reply = SelectionNotifyEvent {
                                response_type: SELECTION_NOTIFY_EVENT,
                                sequence: 0,
                                time: r.time,
                                requestor: r.requestor,
                                selection: r.selection,
                                target: r.target,
                                property: sent,
                            };
                            c.send_event(false, r.requestor, EventMask::NO_EVENT, reply)?;
                            c.flush()?;
                        }
                        _ => {}
                    }
                }
            };
            let _ = serve();
        });
        Ok(())
    }

    pub fn clear() -> Result<(), Error> {
        let (c, _) = open()?;
        c.set_selection_owner(x11rb::NONE, atom(&c, "CLIPBOARD")?, x11rb::CURRENT_TIME)?.check()?;
        Ok(())
    }

    pub fn paste() -> Result<Option<(Vec<PathBuf>, bool)>, Error> {
        let (c, w) = open()?;
        let (clipboard, place) = (atom(&c, "CLIPBOARD")?, atom(&c, "STOWAGE_PASTE")?);
        let get = |m: &str| -> Result<Option<Vec<u8>>, Error> {
            let target = atom(&c, m)?;
            c.convert_selection(w, clipboard, target, place, x11rb::CURRENT_TIME)?;
            c.flush()?;
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                match c.poll_for_event()? {
                    Some(Event::SelectionNotify(e)) if e.target == target => {
                        if e.property == x11rb::NONE {
                            return Ok(None);
                        }
                        // Very long lists come in pieces instead, under another type. Those aren't read.
                        let p = c.get_property(true, w, place, AtomEnum::ANY, 0, (MOST / 4) as u32)?.reply()?;
                        return Ok((p.format == 8).then_some(p.value));
                    }
                    Some(_) => {}
                    None => std::thread::sleep(Duration::from_millis(2)),
                }
            }
            Ok(None)
        };
        Ok(understand(|m| get(m).ok().flatten()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_copied_elsewhere() {
        assert_eq!(paths_in("file:///a%20b/%C3%BC\r\nfile://host/c\n"), Some(vec!["/a b/ü".into(), "/c".into()]));
        assert_eq!(paths_in("/x/y"), Some(vec!["/x/y".into()]));
        assert_eq!(paths_in("just text"), None);
        assert_eq!(paths_in("/x\nnot a path"), None);
        assert_eq!(paths_in(""), None);
    }

    #[test]
    fn every_form_reads_back() {
        let files = vec![PathBuf::from("/a b/100%.txt"), std::ffi::OsString::from_vec(b"/bad\xff".to_vec()).into()];
        for cut in [true, false] {
            let f = forms(&files, cut);
            let get = |skip: &'static str| move |m: &str| f.iter().find(|(n, _)| *n == m && m != skip).map(|(_, b)| b.clone());
            assert_eq!(understand(get.clone()("")), Some((files.clone(), cut)));
            assert_eq!(understand(get(GNOME)), Some((files.clone(), cut)), "as KDE programs read it");
        }
    }

    /// Needs a display of its own: it replaces what's on the clipboard.
    #[test]
    #[ignore]
    fn survives_a_round_trip() {
        let files = vec![PathBuf::from("/a b/ü.txt"), "/c".into()];
        for cut in [true, false] {
            copy(&files, cut).unwrap();
            assert_eq!(paste(), Some((files.clone(), cut)));
        }
        clear();
        assert_eq!(paste(), None);
    }
}
