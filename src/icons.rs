//! Icons from the desktop's icon theme, drawn in the desktop's colours. Read on a thread of its own.

use crate::plasma::{self, Scheme};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

type Key = (String, u32);

pub struct Icons {
    ask: mpsc::Sender<(Arc<Scheme>, u32, Key)>,
    ready: mpsc::Receiver<(u32, Key, Option<ColorImage>)>,
    have: HashMap<Key, Option<TextureHandle>>,
    version: u32,
    ctx: Context,
}

impl Icons {
    pub fn start(ctx: &Context) -> Icons {
        let (ask, asked) = mpsc::channel::<(Arc<Scheme>, u32, Key)>();
        let (tx, ready) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let mut themes: Option<(String, Vec<Theme>)> = None;
            for (s, version, (names, px)) in asked {
                if themes.as_ref().is_none_or(|(n, _)| *n != s.icons) {
                    themes = Some((s.icons.clone(), chain(&s.icons, &folders())));
                }
                let found = find(&themes.as_ref().unwrap().1, &names, px);
                let image = found.and_then(|f| draw(&f, px, &s.css));
                if tx.send((version, (names, px), image)).is_err() {
                    return;
                }
                c.request_repaint();
            }
        });
        Icons { ask, ready, have: HashMap::new(), version: 0, ctx: ctx.clone() }
    }

    /// Takes in what's been read. Call once per frame.
    pub fn poll(&mut self) {
        let version = plasma::version();
        if version != self.version {
            self.version = version;
            self.have.clear();
        }
        while let Ok((version, key, image)) = self.ready.try_recv() {
            if version == self.version {
                let texture = image.map(|i| self.ctx.load_texture(&key.0, i, TextureOptions::LINEAR));
                self.have.insert(key, texture);
            }
        }
    }

    /// The first of these names, separated by spaces, that the theme has. `None` until it's been read.
    pub fn get(&mut self, names: &str, px: f32) -> Option<&TextureHandle> {
        let scheme = plasma::get()?;
        let key = (names.to_string(), (px.round() as u32).clamp(8, 512));
        if !self.have.contains_key(&key) {
            self.have.insert(key.clone(), None);
            let _ = self.ask.send((scheme, self.version, key.clone()));
        }
        self.have[&key].as_ref()
    }
}

struct Theme {
    /// The icon's name, with each file and the sizes it's meant for.
    files: HashMap<String, Vec<(u32, u32, PathBuf)>>,
}

fn folders() -> Vec<PathBuf> {
    let home = dirs::home_dir().map(|h| h.join(".icons"));
    home.into_iter().chain(crate::desktop::data_dirs().into_iter().map(|d| d.join("icons"))).collect()
}

/// The theme, the ones it builds on, and the one everything falls back to.
fn chain(name: &str, bases: &[PathBuf]) -> Vec<Theme> {
    let (mut todo, mut seen, mut out) = (vec![name.to_string()], HashSet::new(), vec![]);
    while let Some(n) = (!todo.is_empty()).then(|| todo.remove(0)) {
        if n.is_empty() || n.contains('/') || !seen.insert(n.clone()) || seen.len() > 12 {
            continue;
        }
        let (theme, parents) = read(&n, bases);
        out.push(theme);
        todo.extend(parents);
        if todo.is_empty() {
            todo.push("hicolor".into());
        }
    }
    out
}

fn read(name: &str, bases: &[PathBuf]) -> (Theme, Vec<String>) {
    let mut theme = Theme { files: HashMap::new() };
    let index = bases.iter().find_map(|b| std::fs::read_to_string(b.join(name).join("index.theme")).ok()).unwrap_or_default();
    let all = crate::desktop::sections(&index);
    let Some(main) = all.get("Icon Theme") else { return (theme, vec![]) };
    for dir in ["Directories", "ScaledDirectories"].iter().flat_map(|k| crate::desktop::list(main.get(*k))) {
        let Some(s) = all.get(&dir) else { continue };
        let n = |k: &str| s.get(k).and_then(|v| v.parse::<u32>().ok());
        let (size, scale) = (n("Size").unwrap_or(48), n("Scale").unwrap_or(1));
        let (from, to) = match s.get("Type").map(String::as_str) {
            Some("Scalable") => (n("MinSize").unwrap_or(size), n("MaxSize").unwrap_or(size)),
            Some("Fixed") => (size, size),
            _ => (size.saturating_sub(n("Threshold").unwrap_or(2)), size + n("Threshold").unwrap_or(2)),
        };
        // Small ones drawn for sharper screens are still plain outlines, so they count as small.
        let scale = if to < 32 { 1 } else { scale };
        for f in bases.iter().filter_map(|b| std::fs::read_dir(b.join(name).join(&dir)).ok()).flatten().flatten() {
            let p = f.path();
            let (Some(stem), Some("svg" | "png")) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|e| e.to_str())) else {
                continue;
            };
            theme.files.entry(stem.into()).or_default().push((from * scale, to * scale, p));
        }
    }
    (theme, crate::desktop::list(main.get("Inherits")))
}

fn find(themes: &[Theme], names: &str, px: u32) -> Option<PathBuf> {
    // The smallest ones are often plain outlines. From 32 up they have colours and shapes to tell them apart.
    let want = px.max(32);
    let far = |&&(from, to, _): &&(u32, u32, PathBuf)| if want < from { (from - want) * 2 } else { want.saturating_sub(to) * 3 };
    names.split(' ').find_map(|n| themes.iter().find_map(|t| t.files.get(n)?.iter().min_by_key(far).map(|f| f.2.clone())))
}

fn draw(path: &Path, px: u32, css: &str) -> Option<ColorImage> {
    use resvg::{tiny_skia, usvg};
    if path.extension().is_some_and(|e| e == "png") {
        let i = image::open(path).ok()?.thumbnail(px, px).into_rgba8();
        return Some(ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i));
    }
    let text = std::fs::read_to_string(path).ok()?;
    let tree = usvg::Tree::from_str(&recolour(&text, css), &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let mut out = tiny_skia::Pixmap::new(px, px)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let k = px as f32 / w.max(h);
    let at = tiny_skia::Transform::from_scale(k, k).post_translate((px as f32 - w * k) / 2.0, (px as f32 - h * k) / 2.0);
    resvg::render(&tree, at, &mut out.as_mut());
    Some(ColorImage::from_rgba_premultiplied([px as usize; 2], out.data()))
}

/// Icons made for this carry a small style sheet with the theme's own colours. The desktop replaces it.
fn recolour(svg: &str, css: &str) -> String {
    let swap = || {
        let id = svg.find("current-color-scheme")?;
        let from = id + svg[id..].find('>')? + 1;
        let to = from + svg[from..].find("</style>")?;
        // What the scheme doesn't have keeps the icon's own colour: later rules win.
        Some(format!("{}{}{css}{}", &svg[..from], svg[from..to].replace("<![CDATA[", "").replace("]]>", ""), &svg[to..]))
    };
    swap().unwrap_or_else(|| svg.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_by_name_size_and_parent_theme() {
        let t = tempfile::tempdir().unwrap();
        let make = |p: &str, s: &str| {
            let p = t.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        make(
            "Own/index.theme",
            "[Icon Theme]\nDirectories=p/16,p/48\nScaledDirectories=p/22@2x\nInherits=Base\n[p/22@2x]\nSize=22\nScale=2\nType=Fixed\n[p/16]\nSize=16\nType=Fixed\n[p/48]\nSize=48\nType=Scalable\nMinSize=32\nMaxSize=256\n",
        );
        make("Base/index.theme", "[Icon Theme]\nDirectories=m\nInherits=Own\n[m]\nSize=32\n");
        make("Own/p/16/folder.svg", "");
        make("Own/p/22@2x/folder.svg", "");
        make("Own/p/48/folder.svg", "");
        make("Base/m/text.png", "");
        let c = chain("Own", &[t.path().into()]);
        let f = |n: &str, px| find(&c, n, px).map(|p| p.strip_prefix(t.path()).unwrap().to_string_lossy().into_owned());
        assert_eq!(f("folder", 20).as_deref(), Some("Own/p/48/folder.svg"), "the coloured one, even when small");
        assert_eq!(f("folder", 44).as_deref(), Some("Own/p/48/folder.svg"), "and on a sharper screen");
        assert_eq!(f("missing text", 20).as_deref(), Some("Base/m/text.png"));
        assert_eq!(f("missing", 20), None);
    }

    #[test]
    fn icons_take_the_schemes_colours() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><defs><style type="text/css" id="current-color-scheme">.ColorScheme-Text{color:#00ff00;}</style></defs><path class="ColorScheme-Text" style="fill:currentColor" d="M0 0h8v8H0z"/></svg>"#;
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("a.svg");
        std::fs::write(&f, svg).unwrap();
        let i = draw(&f, 16, ".ColorScheme-Text{color:#ff0000;}").unwrap();
        assert_eq!(i.pixels[16 * 8 + 8].to_array(), [255, 0, 0, 255]);
    }
}
