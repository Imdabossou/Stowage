//! Settings, pins and the open tabs, kept in `~/.config/stowage/config.json`.

use crate::keys::Keys;
use crate::layout::Node;
use crate::listing::Sort;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Config {
    /// "light", "dark", or empty to follow the system.
    pub theme: String,
    pub hidden: bool,
    pub sort: Sort,
    pub keys: Keys,
    pub pins: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub layout: Option<Node>,
    pub panes: BTreeMap<u64, (Vec<PathBuf>, usize)>,
}

fn file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("stowage/config.json"))
}

/// Also returns a message when the file can't be used.
pub fn load() -> (Config, Option<String>) {
    let Some(path) = file() else { return Default::default() };
    let Ok(text) = std::fs::read_to_string(&path) else { return Default::default() };
    match serde_json::from_str(&text) {
        Ok(c) => (c, None),
        Err(e) => {
            // Keep the damaged file: it may hold pins and shortcuts worth rescuing.
            let _ = std::fs::rename(&path, path.with_extension("json.bad"));
            (Config::default(), Some(format!("The settings couldn't be read, so they were reset. The old file is now config.json.bad. ({e})")))
        }
    }
}

pub fn save(json: &str) -> std::io::Result<()> {
    let path = file().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)
}
