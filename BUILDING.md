# Building Stowage

## Requirements

- [Rust](https://rustup.rs) (stable)
- Linux with OpenGL, on X11 or Wayland
- `bsdtar` (libarchive) for archives other than ZIP. Their tests are skipped without it

## Commands

```sh
cargo run --release                                  # the app
cargo test --locked                                  # tests, without the Trash ones
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
```

The Trash tests are skipped unless you give them a Trash of their own:

```sh
mkdir -p target/sandbox/data
STOWAGE_TEST_TRASH=1 XDG_DATA_HOME=$PWD/target/sandbox/data cargo test --locked
```

## Installing your build

```sh
install -Dm755 target/release/stowage ~/.local/bin/stowage
install -Dm644 assets/stowage.png ~/.local/share/icons/hicolor/256x256/apps/stowage.png
install -Dm644 packaging/stowage.desktop ~/.local/share/applications/stowage.desktop
```

Pushing a `v*` tag runs the checks and publishes a `.tar.gz` as a release.

## Source layout

| File | What |
| --- | --- |
| `src/ops.rs` | Everything that changes files: copy, move, Trash, rename and undo |
| `src/archive.rs`, `src/rename.rs` | Archives, and the new names when renaming many files |
| `src/listing.rs` | Reading and sorting folders, drives, and noticing changes |
| `src/search.rs` | Fuzzy matching and the subfolder search |
| `src/tab.rs` | One open folder: its rows, filter and selection |
| `src/grid.rs` | Where each item goes in every view |
| `src/preview.rs`, `src/thumbs.rs` | The preview panel and thumbnails |
| `src/clipboard.rs`, `src/dnd.rs` | Copy and paste, and dragging, with other programs |
| `src/desktop.rs`, `src/drives.rs` | Installed programs and drives |
| `src/layout.rs` | How panes split the window |
| `src/keys.rs` | The list of commands and their shortcuts |
| `src/config.rs` | `~/.config/stowage/config.json` |
| `src/app.rs`, `src/app/` | The window, dialogs and settings |
| `src/theme.rs`, `src/system_accent.rs` | Light, dark and the system accent colour |
| `src/plasma.rs`, `src/icons.rs` | Plasma's colours and font, and the icon theme |
| `src/service.rs` | Answers "show in folder" from other programs |
| `vendor/` | Two libraries with a fix. See [vendor/README.md](vendor/README.md) |
