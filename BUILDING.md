# Building Stowage

## Requirements

- [Rust](https://rustup.rs) (stable)
- Linux with OpenGL, on X11 or Wayland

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
| `src/listing.rs` | Reading and sorting folders, drives, and noticing changes |
| `src/search.rs` | Fuzzy matching and the subfolder search |
| `src/tab.rs` | One open folder: its rows, filter and selection |
| `src/layout.rs` | How panes split the window |
| `src/keys.rs` | The list of commands and their shortcuts |
| `src/config.rs` | `~/.config/stowage/config.json` |
| `src/app.rs` | The window and dialogs |
| `src/theme.rs`, `src/system_accent.rs` | Light, dark and the system accent colour |
