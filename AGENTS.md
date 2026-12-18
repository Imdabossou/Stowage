# AGENTS.md

File manager for Linux. Rust, egui.

## Commands

- Tests, lint and build: see [BUILDING.md](BUILDING.md). Always run the Trash tests with the sandbox shown there.
- Screenshots: `--theme light|dark --size WxH <folder>...`

## Conventions

- Branches: work on `development`; `main` only gets tested releases.
- Every change to files goes through `ops.rs`. Never overwrite, never delete permanently, and give each new operation an undo step and a test.
- Never touch a drive on the UI thread. A sleeping or disconnected share would freeze the window.
- A new command goes in the table in `keys.rs`. The command box and Settings pick it up from there.
- Follow the system theme and accent colour. Controls must not move when work starts or ends.

## Traps

- Test with a throwaway `HOME`, `XDG_CONFIG_HOME` and `XDG_DATA_HOME`. Otherwise you change your own session and Trash.
- egui only reports a paste when the clipboard holds text. `app.rs` also watches for V being released, so files copied without text still paste.
- egui reports Ctrl, Shift, Alt and Super as key presses of their own. `Shortcut::is_modifier` filters them.
- Autosave runs at the end of `ui()`. Earlier, a change made in a dialog's last frame would be lost.
- Don't update `winit` or `smithay-clipboard` without reading `vendor/README.md`.
- An idle window draws nothing. Anything on a timer has to ask for a repaint.
- `selection()` only returns visible rows. Keep it that way, or Delete could act on rows hidden by the filter.
- Under software rendering, scripted mouse drags need a redraw between press and move.
