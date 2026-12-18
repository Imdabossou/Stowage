//! Small pictures of files, made in the background. Pictures other programs already made are
//! reused, and their thumbnail makers are used for videos, PDFs and the like.

use crate::clipboard;
use crate::desktop;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Decoded pictures take this much memory at most, apart from the ones on screen.
const MEMORY: usize = 256 << 20;
/// Reading a huge file over a slow network isn't worth a small picture.
const BIGGEST: u64 = 300 << 20;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    modified: i64,
    size: u32,
}

#[derive(Default)]
struct Queue {
    /// What's on screen and still missing, so nothing is made for files already scrolled past.
    wanted: Vec<(Key, String)>,
    working: HashSet<Key>,
}

struct Shared {
    queue: Mutex<Queue>,
    more: Condvar,
    stop: AtomicBool,
}

pub enum Thumb {
    Ready(TextureHandle),
    Waiting,
    None,
}

pub struct Thumbs {
    shared: Arc<Shared>,
    made: mpsc::Receiver<(Key, Option<ColorImage>)>,
    have: HashMap<Key, (Option<TextureHandle>, u64)>,
    frame: u64,
}

impl Thumbs {
    pub fn start(ctx: &Context) -> Thumbs {
        let shared = Arc::new(Shared { queue: Mutex::default(), more: Condvar::new(), stop: AtomicBool::new(false) });
        let (tx, made) = mpsc::channel();
        let makers = Arc::new(Makers::load());
        for _ in 0..4 {
            let (shared, tx, ctx, makers) = (shared.clone(), tx.clone(), ctx.clone(), makers.clone());
            std::thread::spawn(move || {
                loop {
                    let mut q = shared.queue.lock().unwrap();
                    let (key, kind) = loop {
                        if shared.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let next = q.wanted.iter().position(|(k, _)| !q.working.contains(k));
                        if let Some(i) = next {
                            break q.wanted.remove(i);
                        }
                        q = shared.more.wait(q).unwrap();
                    };
                    q.working.insert(key.clone());
                    drop(q);
                    // A damaged file must not end the thread.
                    let picture = std::panic::catch_unwind(|| makers.make(&key, &kind)).unwrap_or(None);
                    let sent = tx.send((key.clone(), picture.map(to_egui))).is_ok();
                    let mut q = shared.queue.lock().unwrap();
                    q.working.remove(&key);
                    // Asked for again in the meantime, by every frame that was drawn.
                    q.wanted.retain(|(k, _)| *k != key);
                    drop(q);
                    if !sent {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Thumbs { shared, made, have: HashMap::new(), frame: 0 }
    }

    /// Call once per frame, before any `get`.
    pub fn begin(&mut self, ctx: &Context) {
        self.frame += 1;
        self.shared.queue.lock().unwrap().wanted.clear();
        for (key, picture) in self.made.try_iter() {
            let texture = picture.map(|p| ctx.load_texture("thumb", p, TextureOptions::LINEAR));
            self.have.insert(key, (texture, self.frame));
        }
        let size = |t: &Option<TextureHandle>| t.as_ref().map_or(0, |t| t.byte_size());
        let mut total: usize = self.have.values().map(|(t, _)| size(t)).sum();
        if total > MEMORY || self.have.len() > 20_000 {
            let mut old: Vec<_> = self.have.iter().map(|(k, (_, used))| (*used, k.clone())).collect();
            old.sort_unstable_by_key(|(used, _)| *used);
            for (used, k) in old {
                if (total <= MEMORY * 3 / 4 && self.have.len() < 15_000) || used + 2 >= self.frame {
                    break;
                }
                total -= self.have.remove(&k).map_or(0, |(t, _)| size(&t));
            }
        }
    }

    /// `size` is in real pixels.
    pub fn get(&mut self, path: &Path, modified: i64, kind: &str, size: f32) -> Thumb {
        let size = [128, 256, 512, 1024, 2048].into_iter().find(|s| *s as f32 >= size).unwrap_or(2048);
        let key = Key { path: path.into(), modified, size };
        if let Some((t, used)) = self.have.get_mut(&key) {
            *used = self.frame;
            return t.clone().map_or(Thumb::None, Thumb::Ready);
        }
        self.shared.queue.lock().unwrap().wanted.push((key, kind.into()));
        self.shared.more.notify_one();
        Thumb::Waiting
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        let _q = self.shared.queue.lock().unwrap();
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.more.notify_all();
    }
}

fn to_egui(p: DynamicImage) -> ColorImage {
    let p = p.into_rgba8();
    ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p)
}

/// Types that can have a picture at all, so nothing else is even tried.
pub fn possible(kind: &str) -> bool {
    matches!(kind.split('/').next(), Some("image" | "video" | "model" | "font"))
        || matches!(
            kind,
            "application/pdf" | "application/postscript" | "application/epub+zip" | "application/x-krita" | "application/x-extension-fcstd"
        )
        || kind.starts_with("application/vnd.oasis")
}

/// Programs that make thumbnails, and the types each one handles.
struct Makers(Vec<(String, Vec<String>)>);

impl Makers {
    fn load() -> Makers {
        Makers(desktop::thumbnailers())
    }

    fn make(&self, key: &Key, kind: &str) -> Option<DynamicImage> {
        if std::fs::metadata(&key.path).ok()?.len() > BIGGEST && kind.starts_with("image/") {
            return None;
        }
        if key.size <= 512
            && let Some(p) = ready_made(key)
        {
            return Some(p);
        }
        let own = matches!(
            kind,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/tiff" | "image/vnd.microsoft.icon" | "image/x-icon"
        );
        if own && let Some(p) = open(&key.path) {
            return Some(shrink(p, key.size));
        }
        let (path, size) = (key.path.as_os_str(), key.size.to_string());
        let found = self.0.iter().find(|(_, types)| types.iter().any(|t| t == kind)).map(|(exec, _)| exec);
        let made = found.and_then(|exec| {
            run(|out| {
                desktop::words(exec)
                    .iter()
                    .map(|w| match &w[..] {
                        "%i" => path.into(),
                        "%u" => clipboard::uri(&key.path).into(),
                        "%o" => out.into(),
                        "%s" => size.clone().into(),
                        w => w.into(),
                    })
                    .collect()
            })
        });
        let made = made.or_else(|| match kind {
            "application/pdf" => run(|out| {
                let stem = out.with_extension("");
                let args = ["pdftoppm", "-png", "-singlefile", "-r", "110"].map(Into::into);
                args.into_iter().chain([path.into(), stem.into()]).collect()
            }),
            // The start is often black, but a short video has nothing later on.
            k if k.starts_with("video/") => ["2", "0"].iter().find_map(|at| {
                run(|out| {
                    let a = ["ffmpeg", "-v", "quiet", "-nostdin", "-y", "-ss", at, "-i"].map(Into::into);
                    a.into_iter().chain([path.into(), "-frames:v".into(), "1".into(), out.into()]).collect()
                })
            }),
            _ => None,
        });
        made.map(|p| shrink(p, key.size))
    }
}

fn shrink(p: DynamicImage, size: u32) -> DynamicImage {
    if p.width() <= size && p.height() <= size { p } else { p.thumbnail(size, size) }
}

/// Decodes a picture the right way up, refusing ones that would use up the memory.
fn open(path: &Path) -> Option<DynamicImage> {
    let mut r = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(40_000);
    limits.max_image_height = Some(40_000);
    limits.max_alloc = Some(600 << 20);
    r.limits(limits);
    let mut d = r.into_decoder().ok()?;
    let way = d.orientation().ok();
    let mut p = DynamicImage::from_decoder(d).ok()?;
    if let Some(w) = way {
        p.apply_orientation(w);
    }
    Some(p)
}

/// A thumbnail another program left in the shared folder, if it's still right for the file.
fn ready_made(key: &Key) -> Option<DynamicImage> {
    use md5::{Digest, Md5};
    let name: String = Md5::digest(clipboard::uri(&key.path)).iter().map(|b| format!("{b:02x}")).collect();
    let dir = match key.size {
        128 => "normal",
        256 => "large",
        _ => "x-large",
    };
    let file = dirs::cache_dir()?.join("thumbnails").join(dir).join(name + ".png");
    let reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).ok()?)).read_info().ok()?;
    let fresh = reader.info().uncompressed_latin1_text.iter().any(|t| t.keyword == "Thumb::MTime" && t.text == key.modified.to_string());
    drop(reader);
    fresh.then(|| open(&file)).flatten()
}

/// Runs a program that writes a PNG to the path it's given.
fn run(command: impl FnOnce(&Path) -> Vec<std::ffi::OsString>) -> Option<DynamicImage> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let out = dir.join(format!("stowage-{}-{}.png", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    // Made first, so nobody else can put a link there in a shared folder.
    std::fs::OpenOptions::new().write(true).create_new(true).open(&out).ok()?;
    let c = command(&out);
    let child = Command::new(&c[0]).args(&c[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let picture = child.ok().and_then(|mut child| {
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            match child.try_wait() {
                Ok(Some(s)) => return s.success().then(|| open(&out)).flatten(),
                Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    });
    let _ = std::fs::remove_file(&out);
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_shrink_and_junk_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let (good, bad) = (t.path().join("a.png"), t.path().join("b.png"));
        image::RgbImage::new(600, 300).save(&good).unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let m = Makers(vec![]);
        let make = |p: &PathBuf| m.make(&Key { path: p.clone(), modified: 1, size: 128 }, "image/png");
        assert_eq!(make(&good).map(|p| (p.width(), p.height())), Some((128, 64)));
        assert!(make(&bad).is_none());
    }
}
