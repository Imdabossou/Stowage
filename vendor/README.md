# Changed libraries

Copies from crates.io, without their examples, tests and pictures. Each has one change: it ignores events from a mouse that has just been unplugged.

| Library | Licence | Changed file | What the original does |
| --- | --- | --- | --- |
| `winit` 0.30.13 | Apache-2.0 | `src/platform_impl/linux/wayland/seat/pointer/mod.rs` | Ends the whole program, which could interrupt a running copy |
| `smithay-clipboard` 0.7.3 | MIT | `src/state.rs` | Ends the clipboard's thread, so copying text stops working |

Both happen on Wayland, when the last mouse goes away while it's still sending events. Remove a copy, and its `[patch.crates-io]` line in `Cargo.toml`, once egui uses a release with the fix.
