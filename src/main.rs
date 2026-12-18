mod app;
mod archive;
mod clipboard;
mod config;
mod desktop;
mod dnd;
mod drives;
mod grid;
mod keys;
mod layout;
mod listing;
mod ops;
mod preview;
mod rename;
mod search;
mod system_accent;
mod tab;
mod theme;
mod thumbs;

use std::path::PathBuf;

const HELP: &str = "Stowage: a fast, keyboard-friendly file manager.

Usage: stowage [options] [folder]...
  Each folder opens in its own tab. Without one, your last session comes back.

Options:
  --theme light|dark   use this theme for now
  --size WIDTHxHEIGHT  window size
  --version, --help";

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (mut folders, mut theme, mut size) = (vec![], None, [1200.0, 760.0]);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--help" | "-h") => return println!("{HELP}"),
            Some("--version") => return println!("Stowage {}", env!("CARGO_PKG_VERSION")),
            Some("--theme") => theme = args.next().and_then(|v| v.into_string().ok()),
            Some("--size") => {
                let v = args.next().and_then(|v| v.into_string().ok()).unwrap_or_default();
                if let Some((Ok(w), Ok(h))) = v.split_once('x').map(|(w, h)| (w.parse(), h.parse())) {
                    size = [w, h];
                }
            }
            _ => {
                let p = PathBuf::from(a);
                folders.push(std::path::absolute(&p).unwrap_or(p));
            }
        }
    }
    if let Err(e) = app::run(folders, theme, size) {
        eprintln!("Stowage couldn't open its window: {e}");
        std::process::exit(1);
    }
}
