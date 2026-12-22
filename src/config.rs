//! Settings, pins and the open tabs, kept in `~/.config/stowage/config.json`.

use crate::keys::Keys;
use crate::layout::Node;
use crate::listing::{Column, Sort};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    #[default]
    List,
    Tree,
    Columns,
    Grid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Group {
    #[default]
    None,
    Kind,
    Date,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Look {
    pub mode: Mode,
    pub sort: Sort,
    pub group: Group,
    /// How big pictures are in the grid.
    pub zoom: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look { mode: Mode::List, sort: Sort::default(), group: Group::None, zoom: 96.0 }
    }
}

/// One folder's own look.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Rule {
    pub look: Look,
    /// Also for the folders inside it.
    pub below: bool,
}

/// Colours chosen instead of the usual ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Colours {
    pub accent: Option<[u8; 3]>,
    pub background: Option<[u8; 3]>,
    pub panes: Option<[u8; 3]>,
    pub text: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Style {
    pub scale: f32,
    /// How tall a line in a list is.
    pub row: f32,
    pub animations: bool,
    pub tips: bool,
    /// Leave the title bar to the desktop, instead of putting the tabs there.
    pub title_bar: bool,
    pub light: Colours,
    pub dark: Colours,
}

impl Default for Style {
    fn default() -> Self {
        Style { scale: 1.0, row: 25.0, animations: true, tips: true, title_bar: false, light: Colours::default(), dark: Colours::default() }
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Config {
    /// "light", "dark", or empty to follow the system.
    pub theme: String,
    pub hidden: bool,
    /// How folders look unless a rule says otherwise.
    pub look: Look,
    pub rules: BTreeMap<PathBuf, Rule>,
    /// The panel on the right.
    pub preview: bool,
    /// The places on the left.
    pub no_places: bool,
    /// Headings on the left that are folded up.
    pub folded: BTreeSet<String>,
    /// Columns that aren't shown, and how wide the others are.
    pub no_columns: BTreeSet<Column>,
    pub widths: BTreeMap<Column, f32>,
    /// Work out how much is in each folder. Off by default: it reads everything below.
    pub folder_sizes: bool,
    pub style: Style,
    /// Lists can be scrolled until the last item is at the top.
    pub past_end: bool,
    /// Double-clicking an empty spot opens the parent folder.
    pub empty_up: bool,
    /// Don't remember which folders were visited.
    pub forget: bool,
    pub keys: Keys,
    /// Extra names for commands, by command.
    pub aliases: BTreeMap<String, String>,
    pub pins: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    /// What's listed on the left: files and folders opened lately, and whether each is a folder.
    pub lately: Vec<(PathBuf, bool)>,
    /// Folders whose tabs are locked.
    pub locked: Vec<PathBuf>,
    /// What opened folders before Stowage did.
    pub before: Option<String>,
    /// Closed tabs, the last one closed at the end.
    pub closed: Vec<PathBuf>,
    pub layouts: BTreeMap<String, (Node, SavedPanes)>,
    pub layout: Option<Node>,
    pub panes: SavedPanes,
}

impl Config {
    /// The folder whose rule decides how `dir` looks.
    pub fn rule_for(&self, dir: &std::path::Path) -> Option<PathBuf> {
        if self.rules.contains_key(dir) {
            return Some(dir.into());
        }
        dir.ancestors().skip(1).find(|a| self.rules.get(*a).is_some_and(|r| r.below)).map(PathBuf::from)
    }

    pub fn look_of(&self, dir: &std::path::Path) -> Look {
        self.rule_for(dir).map_or(self.look, |r| self.rules[&r].look)
    }

    /// Changes the look wherever this folder gets it from.
    pub fn change_look(&mut self, dir: &std::path::Path, change: impl FnOnce(&mut Look)) {
        match self.rule_for(dir) {
            Some(r) => change(&mut self.rules.get_mut(&r).unwrap().look),
            None => change(&mut self.look),
        }
    }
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
    write(file().ok_or(std::io::ErrorKind::NotFound)?, json)
}

fn write(path: PathBuf, json: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    // It may be a link into a folder where someone keeps all their settings.
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn saving_keeps_a_link() {
        let t = tempfile::tempdir().unwrap();
        let (own, link) = (t.path().join("own/config.json"), t.path().join("stowage/config.json"));
        write(own.clone(), "1").unwrap();
        std::fs::create_dir(t.path().join("stowage")).unwrap();
        std::os::unix::fs::symlink(&own, &link).unwrap();
        write(link.clone(), "2").unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(own).unwrap(), "2");
        assert_eq!(std::fs::read_dir(t.path().join("own")).unwrap().count(), 1);
    }

    #[test]
    fn the_nearest_rule_decides() {
        let mut c = Config::default();
        let rule = |mode, below| Rule { look: Look { mode, ..Look::default() }, below };
        c.rules.insert("/p".into(), rule(Mode::Grid, true));
        c.rules.insert("/p/a".into(), rule(Mode::Tree, false));
        let mode = |c: &Config, d: &str| c.look_of(Path::new(d)).mode;
        assert_eq!(["/", "/p", "/p/a", "/p/a/b", "/px"].map(|d| mode(&c, d)), [Mode::List, Mode::Grid, Mode::Tree, Mode::Grid, Mode::List]);
        c.change_look(Path::new("/p/a/b"), |l| l.mode = Mode::Columns);
        assert_eq!(["/p", "/p/x", "/q"].map(|d| mode(&c, d)), [Mode::Columns, Mode::Columns, Mode::List]);
    }
}
