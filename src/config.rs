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
    pub panes: SavedPanes,
}

/// The folders open in each pane, and which one is in front.
pub type SavedPanes = BTreeMap<u64, (Vec<PathBuf>, usize)>;

fn file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("stowage/config.json"))
}

pub struct Read {
    pub config: Config,
    pub problem: Option<String>,
    /// False if the file is there but has to be left alone.
    pub may_save: bool,
}

pub fn load() -> Read {
    let fresh = || Read { config: Config::default(), problem: None, may_save: true };
    let Some(path) = file() else { return fresh() };
    let problem = match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return fresh(),
        Err(e) => e.to_string(),
        Ok(text) => match serde_json::from_str(&text) {
            Ok(config) => return Read { config, ..fresh() },
            Err(e) => e.to_string(),
        },
    };
    // Keep the damaged file: it may hold pins and shortcuts worth rescuing.
    let moved = std::fs::rename(&path, path.with_extension("json.bad")).is_ok();
    let rest = if moved { "so they were reset. The old file is now config.json.bad." } else { "so changes won't be saved this time." };
    Read { problem: Some(format!("The settings couldn't be read, {rest} ({problem})")), may_save: moved, ..fresh() }
}

pub fn save(json: &str) -> std::io::Result<()> {
    let path = file().ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)
}
