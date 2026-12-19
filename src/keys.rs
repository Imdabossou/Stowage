//! Every command the app has, and the shortcuts that run them.

use eframe::egui::{Event, Key, Modifiers};
use std::collections::BTreeMap;

macro_rules! actions {
    ($($id:ident $label:literal $key:literal)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Action { $($id),* }
        impl Action {
            pub const ALL: &[Action] = &[$(Action::$id),*];
            pub fn id(self) -> &'static str { match self { $(Action::$id => stringify!($id)),* } }
            pub fn label(self) -> &'static str { match self { $(Action::$id => $label),* } }
            pub fn default_key(self) -> &'static str { match self { $(Action::$id => $key),* } }
        }
    };
}

actions! {
    Palette "Commands and folders" "Ctrl+P"
    GoTo "Type a path" "Ctrl+L"
    Filter "Filter this folder" "Ctrl+F"
    Search "Search in subfolders" "Ctrl+Shift+F"
    Back "Back" "Alt+Left"
    Forward "Forward" "Alt+Right"
    Up "Parent folder" "Alt+Up"
    Home "Home folder" "Alt+Home"
    Computer "All drives" "Alt+Shift+Home"
    Refresh "Refresh" "F5"
    OpenWith "Open with another program" "Ctrl+Enter"
    NewTab "New tab" "Ctrl+T"
    CloseTab "Close tab" "Ctrl+W"
    LockTab "Lock or unlock this tab" ""
    ReopenTab "Reopen closed tab" "Ctrl+Shift+T"
    FindTab "Find a tab" "Ctrl+E"
    NextTab "Next tab" "Ctrl+Tab"
    PrevTab "Previous tab" "Ctrl+Shift+Tab"
    SplitRight "Split pane to the right" "Ctrl+D"
    SplitDown "Split pane downwards" "Ctrl+Shift+D"
    NextPane "Next pane" "F6"
    NewFolder "New folder" "Ctrl+Shift+N"
    NewFile "New empty file" "Ctrl+N"
    Rename "Rename" "F2"
    LookInside "Look inside the archive" ""
    Extract "Unpack here" ""
    Compress "Compress to ZIP" ""
    Trash "Move to Trash" "Delete"
    PutBack "Put back from the Trash" ""
    EmptyTrash "Empty the Trash…" ""
    Undo "Undo" "Ctrl+Z"
    CopyOther "Copy to the next pane" "Ctrl+Shift+C"
    MoveOther "Move to the next pane" "Ctrl+Shift+M"
    CopyPath "Copy path as text" "Ctrl+Alt+C"
    CopyQuoted "Copy path with quotes, for a terminal" ""
    SelectAll "Select all" "Ctrl+A"
    Invert "Invert selection" "Ctrl+I"
    Hidden "Show or hide hidden files" "Ctrl+H"
    ViewList "View as a list" "Ctrl+1"
    ViewTree "View as a tree" "Ctrl+2"
    ViewColumns "View as columns" "Ctrl+3"
    ViewGrid "View as icons" "Ctrl+4"
    ZoomIn "Bigger icons" "Ctrl+Plus"
    ZoomOut "Smaller icons" "Ctrl+Minus"
    Preview "Show or hide the preview" "F3"
    Places "Show or hide the places" "F9"
    Pin "Pin or unpin this folder" "Ctrl+B"
    Terminal "Open a terminal here" "F4"
    Layouts "Open a saved layout" ""
    SaveLayout "Save these panes and tabs as a layout" ""
    Settings "Settings" "Ctrl+Comma"
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl Shortcut {
    pub fn parse(s: &str) -> Option<Shortcut> {
        let mut out = Shortcut { ctrl: false, alt: false, shift: false, key: Key::F1 };
        let mut parts = s.split('+').peekable();
        while let Some(p) = parts.next() {
            match p {
                _ if parts.peek().is_none() => out.key = Key::from_name(p)?,
                "Ctrl" => out.ctrl = true,
                "Alt" => out.alt = true,
                "Shift" => out.shift = true,
                _ => return None,
            }
        }
        Some(out)
    }

    /// Ctrl, Shift and so on arrive as key presses of their own, which never mean anything here.
    pub fn is_modifier(key: Key) -> bool {
        ["Shift", "Control", "Alt", "Super"].iter().any(|m| key.name().starts_with(m))
    }

    pub fn from_press(key: Key, m: Modifiers) -> Shortcut {
        // Plus is above the equals sign on many keyboards, so take either, with or without Shift.
        let plus = m.ctrl && matches!(key, Key::Plus | Key::Equals);
        Shortcut { ctrl: m.ctrl, alt: m.alt, shift: m.shift && !plus, key: if plus { Key::Plus } else { key } }
    }

    /// Plain letters filter the list, and the list needs its own keys.
    pub fn allowed(self) -> bool {
        let function = self.key.name().len() > 1 && self.key.name().starts_with('F') && self.key.name()[1..].parse::<u8>().is_ok();
        let clipboard = self.ctrl && !self.alt && !self.shift && matches!(self.key, Key::C | Key::X | Key::V);
        (self.ctrl || self.alt || function || self.key == Key::Delete) && !clipboard
    }
}

impl std::fmt::Display for Shortcut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(self.key.name())
    }
}

/// One or more presses in a row, like `Ctrl+K Ctrl+S`.
pub type Presses = Vec<Shortcut>;

pub fn parse(s: &str) -> Option<Presses> {
    s.split(' ').map(Shortcut::parse).collect()
}

pub fn show(p: &[Shortcut]) -> String {
    p.iter().map(Shortcut::to_string).collect::<Vec<_>>().join(" ")
}

/// Only the changes from the defaults are saved. An empty string means no shortcut.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Keys(BTreeMap<String, String>);

impl Keys {
    pub fn get(&self, a: Action) -> Option<Presses> {
        parse(self.0.get(a.id()).map_or(a.default_key(), String::as_str))
    }

    pub fn text(&self, a: Action) -> String {
        self.get(a).map(|s| show(&s)).unwrap_or_default()
    }

    /// Gives `a` this shortcut. Commands whose own one could then no longer be told apart lose theirs.
    pub fn set(&mut self, a: Action, s: &[Shortcut]) -> Vec<Action> {
        let same = |o: &Presses| o.starts_with(s) || s.starts_with(o);
        let lost: Vec<_> = Action::ALL.iter().copied().filter(|&o| o != a && self.get(o).is_some_and(|o| same(&o))).collect();
        for o in &lost {
            self.remove(*o);
        }
        self.0.insert(a.id().into(), show(s));
        lost
    }

    pub fn remove(&mut self, a: Action) {
        self.0.insert(a.id().into(), String::new());
    }

    pub fn reset(&mut self) {
        self.0.clear();
    }

    /// Takes the shortcuts pressed this frame out of `events`. `begun` is a longer one that isn't finished yet.
    pub fn take(&self, events: &mut Vec<Event>, typing: bool, begun: &mut Presses) -> Vec<Action> {
        let mut out = vec![];
        let mut swallow = false;
        events.retain(|e| {
            if matches!(e, Event::Copy | Event::Cut | Event::Paste(_)) {
                begun.clear();
            }
            if matches!(e, Event::Text(_)) && (swallow || !begun.is_empty()) {
                return false;
            }
            let Event::Key { key, pressed: true, modifiers, repeat, .. } = e else { return true };
            if Shortcut::is_modifier(*key) {
                return true;
            }
            let s = Shortcut::from_press(*key, *modifiers);
            if !begun.is_empty() {
                if *repeat {
                    return false;
                }
                swallow = true;
                begun.push(s);
                if let Some(a) = Action::ALL.iter().copied().find(|&a| self.get(a).as_ref() == Some(begun)) {
                    out.push(a);
                    begun.clear();
                } else if !self.begins(begun) {
                    begun.clear();
                }
                return false;
            }
            // These edit text while a text box is in use.
            if typing && (s.key == Key::Delete || (s.ctrl && !s.alt && !s.shift && matches!(s.key, Key::A | Key::Z))) {
                return true;
            }
            match Action::ALL.iter().copied().find(|&a| self.get(a).as_deref() == Some(&[s])) {
                Some(a) => {
                    // Holding a key down must not delete, undo or create again and again.
                    if !repeat || matches!(a, Action::NextTab | Action::PrevTab) {
                        out.push(a);
                    }
                    false
                }
                None if !repeat && self.begins(&[s]) => {
                    begun.push(s);
                    false
                }
                None => true,
            }
        });
        out
    }

    /// Whether some longer shortcut starts like this.
    fn begins(&self, s: &[Shortcut]) -> bool {
        Action::ALL.iter().any(|&a| self.get(a).is_some_and(|k| k.len() > s.len() && k.starts_with(s)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_are_allowed_and_unique() {
        let mut seen = vec![];
        for &a in Action::ALL.iter().filter(|a| !a.default_key().is_empty()) {
            let s = Shortcut::parse(a.default_key()).unwrap_or_else(|| panic!("{a:?}"));
            assert!(s.allowed() && !seen.contains(&s), "{a:?}");
            assert_eq!(Shortcut::parse(&s.to_string()), Some(s));
            seen.push(s);
        }
    }

    #[test]
    fn holding_a_key_runs_its_command_once() {
        let press = |repeat| Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE };
        let mut events = vec![press(false), press(true), press(true)];
        assert_eq!(Keys::default().take(&mut events, false, &mut vec![]), [Action::Trash]);
        assert!(events.is_empty());
    }

    #[test]
    fn rebinding_takes_the_key_from_its_old_command() {
        let mut k = Keys::default();
        let s = parse("Ctrl+T").unwrap();
        assert_eq!(k.set(Action::Rename, &s), [Action::NewTab]);
        assert_eq!((k.get(Action::Rename), k.get(Action::NewTab)), (Some(s), None));
    }

    #[test]
    fn presses_in_a_row() {
        let mut k = Keys::default();
        let set = |k: &mut Keys, a, s: &str| k.set(a, &parse(s).unwrap());
        assert_eq!(set(&mut k, Action::Rename, "Ctrl+K R"), []);
        assert_eq!(set(&mut k, Action::Trash, "Ctrl+K Ctrl+K"), []);
        assert_eq!(k.text(Action::Rename), "Ctrl+K R");
        let press = |key, ctrl| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if ctrl { Modifiers::CTRL } else { Modifiers::NONE },
        };
        let mut begun = vec![];
        let mut events = vec![press(Key::K, true)];
        assert_eq!((k.take(&mut events, false, &mut begun), events.len(), begun.len()), (vec![], 0, 1));
        let mut events = vec![press(Key::ControlLeft, true), press(Key::R, false), Event::Text("r".into())];
        assert_eq!((k.take(&mut events, false, &mut begun), events.len(), begun.len()), (vec![Action::Rename], 1, 0));
        let mut events = vec![press(Key::K, true), press(Key::X, false), Event::Text("x".into())];
        assert_eq!((k.take(&mut events, false, &mut begun), events.len(), begun.len()), (vec![], 0, 0));
        // A shorter one would always win, so both longer ones have to go.
        assert_eq!(set(&mut k, Action::NewTab, "Ctrl+K"), [Action::Rename, Action::Trash]);
    }
}
