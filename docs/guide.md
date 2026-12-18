# Using Stowage

## Getting around

Start typing to filter the folder you're in. Enter opens the best match, and Escape clears the filter. Turn on **Subfolders** (Ctrl+Shift+F) to search everything below the folder.

Search words can be in any order, and letters can be skipped: `rdm` finds `README.md`. A word starting with a dot means a file extension, so `lake .jpg` finds JPEG files with "lake" in the name or folder.

| Keys | What they do |
|---|---|
| Ctrl+P | Commands and folders |
| Ctrl+L | Type a path. Tab completes it |
| Backspace or Alt+Up | Parent folder |
| Alt+Left, Alt+Right | Back, forward |
| Ctrl+T, Ctrl+W | New tab, close tab |
| Ctrl+D, Ctrl+Shift+D | Split to the right, split downwards |
| F6 | Next pane |
| Ctrl+Shift+C, Ctrl+Shift+M | Copy or move to the next pane |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut, paste |
| F2, Delete, Ctrl+Z | Rename, move to Trash, undo |
| Ctrl+H | Show or hide hidden files |

Change any of them in Settings (Ctrl+Comma), apart from copy, cut, paste and the keys that move around the list.

With the mouse, drag a tab to the edge of a pane to split it, middle-click a folder to open it in a new tab, and drop files on any pane, folder or place in the sidebar.

## How your files are protected

- **Nothing is overwritten.** If a name is taken, you choose: keep both, skip, or replace. Replace moves the old item to the Trash first. Folders are replaced whole, not merged.
- **Deleting means the Trash.** There's no permanent delete. If a drive has no Trash, the item is left alone and you're told.
- **Copies appear when they're complete.** A copy that fails or is cancelled is removed.
- **Undo** covers copy, move, rename, new items and Trash, for as long as the window is open. Undoing a copy moves the copy to the Trash.
- Moving to another drive removes each original only after its copy is safely written. An original that changed during the move is kept.

## Not there yet

- Previews, thumbnails and renaming many files at once
- "Open with" and a properties window. Files open in your default program
- Mounting and ejecting drives. Drives that are already mounted appear in the sidebar
- Copying files to another file manager pastes their paths as text. The other direction works if that program also puts the paths on the clipboard as text
- Changes inside a file don't refresh its size until you press F5
