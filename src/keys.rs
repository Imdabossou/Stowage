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
    Refresh "Refresh" "F5"
    OpenWith "Open with another program" "Ctrl+Enter"
    NewTab "New tab" "Ctrl+T"
    CloseTab "Close tab" "Ctrl+W"
    NextTab "Next tab" "Ctrl+Tab"
    PrevTab "Previous tab" "Ctrl+Shift+Tab"
    SplitRight "Split pane to the right" "Ctrl+D"
    SplitDown "Split pane downwards" "Ctrl+Shift+D"
    NextPane "Next pane" "F6"
    NewFolder "New folder" "Ctrl+Shift+N"
    NewFile "New empty file" "Ctrl+N"
    Rename "Rename" "F2"
    Trash "Move to Trash" "Delete"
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
    Pin "Pin or unpin this folder" "Ctrl+B"
    Terminal "Open a terminal here" "F4"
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

/// Only the changes from the defaults are saved. An empty string means no shortcut.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Keys(BTreeMap<String, String>);

impl Keys {
    pub fn get(&self, a: Action) -> Option<Shortcut> {
        Shortcut::parse(self.0.get(a.id()).map_or(a.default_key(), String::as_str))
    }

    pub fn text(&self, a: Action) -> String {
        self.get(a).map(|s| s.to_string()).unwrap_or_default()
    }

    /// Gives `a` this shortcut, taking it from whatever had it.
    pub fn set(&mut self, a: Action, s: Shortcut) -> Option<Action> {
        let old = Action::ALL.iter().copied().find(|&o| o != a && self.get(o) == Some(s));
        if let Some(o) = old {
            self.0.insert(o.id().into(), String::new());
        }
        self.0.insert(a.id().into(), s.to_string());
        old
    }

    pub fn reset(&mut self) {
        self.0.clear();
    }

    /// Takes the shortcuts pressed this frame out of `events`.
    pub fn take(&self, events: &mut Vec<Event>, typing: bool) -> Vec<Action> {
        let mut out = vec![];
        events.retain(|e| {
            let Event::Key { key, pressed: true, modifiers, repeat, .. } = e else { return true };
            let s = Shortcut::from_press(*key, *modifiers);
            // These edit text while a text box is in use.
            if typing && (s.key == Key::Delete || (s.ctrl && !s.alt && !s.shift && matches!(s.key, Key::A | Key::Z))) {
                return true;
            }
            match Action::ALL.iter().copied().find(|&a| self.get(a) == Some(s)) {
                Some(a) => {
                    // Holding a key down must not delete, undo or create again and again.
                    if !repeat || matches!(a, Action::NextTab | Action::PrevTab) {
                        out.push(a);
                    }
                    false
                }
                None => true,
            }
        });
        out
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
        assert_eq!(Keys::default().take(&mut events, false), [Action::Trash]);
        assert!(events.is_empty());
    }

    #[test]
    fn rebinding_takes_the_key_from_its_old_command() {
        let mut k = Keys::default();
        let s = Shortcut::parse("Ctrl+T").unwrap();
        assert_eq!(k.set(Action::Rename, s), Some(Action::NewTab));
        assert_eq!((k.get(Action::Rename), k.get(Action::NewTab)), (Some(s), None));
    }
}
