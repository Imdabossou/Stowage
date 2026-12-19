//! The colours, icons and font chosen in Plasma's System Settings, followed as they change.

use crate::theme::Palette;
use eframe::egui::{self, Color32};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq)]
pub struct Scheme {
    pub dark: bool,
    pub palette: Palette,
    pub red: Color32,
    /// What Plasma puts into icons so that they match the colours.
    pub css: String,
    /// The icon theme's name.
    pub icons: String,
    pub font: String,
}

type Values = HashMap<(String, String), String>;

static NOW: RwLock<Option<Arc<Scheme>>> = RwLock::new(None);
static VERSION: AtomicU32 = AtomicU32::new(0);

/// `None` on other desktops.
pub fn get() -> Option<Arc<Scheme>> {
    NOW.read().unwrap().clone()
}

/// Goes up with every change.
pub fn version() -> u32 {
    VERSION.load(Ordering::Relaxed)
}

/// Reads the settings now, so the first frame has the right colours, and keeps an eye on them.
pub fn start(ctx: &egui::Context) {
    let on_plasma = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("kde")));
    if !on_plasma {
        return;
    }
    let files = files();
    let mut seen = stamps(&files);
    set(read(&files));
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = stamps(&files);
            if now != seen {
                seen = now;
                if set(read(&files)) {
                    ctx.request_repaint();
                }
            }
        }
    });
}

fn set(s: Option<Scheme>) -> bool {
    let mut now = NOW.write().unwrap();
    // A file caught halfway through being written looks empty. The next change brings the rest.
    if s.is_none() || now.as_deref() == s.as_ref() {
        return false;
    }
    *now = s.map(Arc::new);
    VERSION.fetch_add(1, Ordering::Relaxed);
    true
}

/// The user's settings, then what the chosen global theme sets, then the system's.
fn files() -> Vec<PathBuf> {
    let config = dirs::config_dir().unwrap_or_default();
    vec![config.join("kdeglobals"), config.join("kdedefaults/kdeglobals"), "/etc/xdg/kdeglobals".into()]
}

fn stamps(files: &[PathBuf]) -> Vec<Option<SystemTime>> {
    files.iter().map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect()
}

fn read(files: &[PathBuf]) -> Option<Scheme> {
    let mut v = Values::new();
    for f in files {
        add(&mut v, &std::fs::read_to_string(f).unwrap_or_default());
    }
    // Normally the colours are copied into the settings. If not, they're in the scheme's own file,
    // and Plasma starts out with Breeze.
    let chosen = v.get(&("General".into(), "ColorScheme".into())).filter(|n| !n.contains('/')).cloned();
    if !v.keys().any(|(g, _)| g == "Colors:View") {
        let name = chosen.unwrap_or_else(|| "BreezeLight".into());
        let dirs = crate::desktop::data_dirs();
        let text = dirs.iter().find_map(|d| std::fs::read_to_string(d.join(format!("color-schemes/{name}.colors"))).ok())?;
        add(&mut v, &text);
    }
    scheme(&v)
}

/// Adds what isn't set yet, so files have to be read from the most to the least important.
fn add(v: &mut Values, text: &str) {
    let mut group = String::new();
    for l in text.lines().map(str::trim) {
        if let Some(g) = l.strip_prefix('[').and_then(|g| g.strip_suffix(']')) {
            group = g.into();
        } else if let Some((k, x)) = l.split_once('=').filter(|_| !l.starts_with('#')) {
            // Keys can carry flags, like `font[$i]`.
            let k = k.split("[$").next().unwrap_or(k).trim();
            v.entry((group.clone(), k.into())).or_insert_with(|| x.trim().into());
        }
    }
}

fn scheme(v: &Values) -> Option<Scheme> {
    let value = |g: &str, k: &str| v.get(&(g.to_string(), k.to_string())).map(String::as_str);
    let color = |g: &str, k: &str| parse(value(&format!("Colors:{g}"), k)?);
    let (card, text) = (color("View", "BackgroundNormal")?, color("View", "ForegroundNormal")?);
    let light = |c: Color32| 0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b());
    let mix = |t: f32| card.lerp_to_gamma(text, t);
    let accent = color("Selection", "BackgroundNormal").or_else(|| color("View", "DecorationFocus")).unwrap_or(text);
    let button = color("Button", "BackgroundNormal").filter(|b| (light(*b) - light(card)).abs() > 8.0);
    let frame = value("KDE", "frameContrast").and_then(|f| f.parse::<f32>().ok()).filter(|f| (0.0..=1.0).contains(f)).unwrap_or(0.2);
    let dark = light(card) < light(text);
    let palette = Palette {
        bg: color("Window", "BackgroundNormal").unwrap_or(card),
        card,
        card_stroke: mix(frame),
        text,
        weak: color("View", "ForegroundInactive").unwrap_or_else(|| mix(0.62)),
        accent,
        track: button.unwrap_or_else(|| mix(0.12)),
    };
    let mut css = String::new();
    for (class, g, k) in [
        ("Text", "Window", "ForegroundNormal"),
        ("Background", "Window", "BackgroundNormal"),
        ("Highlight", "Selection", "BackgroundNormal"),
        ("HighlightedText", "Selection", "ForegroundNormal"),
        ("Accent", "Selection", "BackgroundNormal"),
        ("PositiveText", "Window", "ForegroundPositive"),
        ("NeutralText", "Window", "ForegroundNeutral"),
        ("NegativeText", "Window", "ForegroundNegative"),
        ("ActiveText", "Window", "ForegroundActive"),
        ("ViewText", "View", "ForegroundNormal"),
        ("ViewBackground", "View", "BackgroundNormal"),
        ("ViewHover", "View", "DecorationHover"),
        ("ViewFocus", "View", "DecorationFocus"),
        ("ButtonText", "Button", "ForegroundNormal"),
        ("ButtonBackground", "Button", "BackgroundNormal"),
        ("ButtonHover", "Button", "DecorationHover"),
        ("ButtonFocus", "Button", "DecorationFocus"),
    ] {
        if let Some(c) = color(g, k) {
            css.push_str(&format!(".ColorScheme-{class}{{color:#{:02x}{:02x}{:02x};}}", c.r(), c.g(), c.b()));
        }
    }
    Some(Scheme {
        dark,
        palette,
        red: color("View", "ForegroundNegative").unwrap_or(Color32::from_rgb(0xda, 0x44, 0x53)),
        css,
        icons: value("Icons", "Theme").unwrap_or(if dark { "breeze-dark" } else { "breeze" }).into(),
        font: value("General", "font").and_then(|f| f.split(',').next()).filter(|f| !f.is_empty()).unwrap_or("Noto Sans").into(),
    })
}

/// "61,174,233", or "#3daee9".
fn parse(s: &str) -> Option<Color32> {
    if s.starts_with('#') {
        return Color32::from_hex(s).ok();
    }
    let mut n = s.split(',').map(|n| n.trim().parse::<u8>().ok());
    Some(Color32::from_rgb(n.next()??, n.next()??, n.next()??))
}

/// The font's file and its number inside that file. Starts a program: not for the UI thread.
pub fn font_file(name: &str) -> Option<(PathBuf, u32)> {
    let name = name.replace(['\\', ':', '-', ','], " ");
    let o = std::process::Command::new("fc-match").args(["-f", "%{file}|%{index}", &format!("{name}:regular")]).output().ok()?;
    let o = String::from_utf8(o.stdout).ok()?;
    let (file, index) = o.split_once('|')?;
    let known = matches!(Path::new(file).extension()?.to_str()?, "ttf" | "otf" | "ttc" | "otc");
    known.then(|| (file.into(), index.parse::<u32>().unwrap_or(0) & 0xffff))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLED: &str = "[Colors:View]\nBackgroundNormal=0,0,0\nForegroundNormal=252,252,252\nForegroundInactive=161,169,177\n\
        [Colors:Window]\nBackgroundNormal=0,0,0\nForegroundNormal=252,252,252\n[Colors:Button]\nBackgroundNormal=0,0,0\n\
        [Colors:Selection]\nBackgroundNormal=85,0,0\n[General]\nfont=Inter,10,-1\n";

    #[test]
    fn a_black_scheme_stays_black_and_readable() {
        let mut v = Values::new();
        add(&mut v, OLED);
        add(&mut v, "[Icons]\nTheme=Papirus\n[Colors:View]\nBackgroundNormal=9,9,9\n");
        let s = scheme(&v).unwrap();
        assert!(s.dark);
        assert_eq!((s.palette.bg, s.palette.card, s.palette.accent), (Color32::BLACK, Color32::BLACK, Color32::from_rgb(85, 0, 0)));
        assert!(s.palette.track.r() > 15 && s.palette.card_stroke.r() > 30, "buttons and lines can be seen: {:?}", s.palette);
        assert_eq!((&*s.icons, &*s.font), ("Papirus", "Inter"));
        assert!(s.css.contains(".ColorScheme-Accent{color:#550000;}"));
    }

    #[test]
    fn without_colours_there_is_no_scheme() {
        let mut v = Values::new();
        add(&mut v, "[General]\nfont=Inter,10\n[Colors:View]\nBackgroundNormal=1,2\n");
        assert_eq!(scheme(&v), None);
    }
}
