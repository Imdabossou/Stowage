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
| Ctrl+Shift+T, Ctrl+E | Reopen a closed tab, find a tab |
| Ctrl+D, Ctrl+Shift+D | Split to the right, split downwards |
| F6 | Next pane |
| Ctrl+1 to Ctrl+4 | View as a list, tree, columns or icons |
| Ctrl+Plus, Ctrl+Minus | Bigger or smaller icons |
| F3 | Show or hide the preview |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut, paste |
| Ctrl+Shift+C, Ctrl+Shift+M | Copy or move to the next pane |
| F2, Delete, Ctrl+Z | Rename, move to Trash, undo |
| Ctrl+Enter | Open with another program |
| F4 | Open a terminal here |
| Ctrl+H | Show or hide hidden files |

Change any of them in Settings (Ctrl+Comma), apart from copy, cut, paste and the keys that move around the list. A shortcut can be two steps, such as Ctrl+K and then R.

With the mouse, drag a tab to the edge of a pane to split it, middle-click a folder to open it in a new tab, and drop files on any pane, folder or place in the sidebar.

## Views

The **View** button sets the view, the order and the grouping. It applies to every folder unless you choose "Just this folder" or "This folder and everything inside it" in the same menu. Grouping works in the list and icon views.

To keep a set of panes and tabs, press Ctrl+P and choose "Save these panes and tabs as a layout". Settings has a page for your saved layouts.

## Renaming many files

Select the files and press F2. The window shows every new name before anything changes. You can find and replace text, change the case, or build names from these:

| Write | To get |
|---|---|
| `{name}` | The old name |
| `{ext}` | The ending. Without it, the old ending stays where it is |
| `{n}`, `{n:3}` | A number, or one with at least three digits |
| `{date}`, `{time}` | When the file was last changed |
| `{id}` | Eight letters and digits, different for every file |

All the files are renamed together, or none are.

## Archives

Right-click an archive to look inside it, or to unpack it. From the archive's window you can unpack only what you select, or drag it to a folder. Right-click anything else to compress it to a ZIP.

ZIP files work without extra programs. Others, such as 7z, RAR and tar, need `bsdtar`, which comes with libarchive (the `libarchive-tools` package on Debian and Ubuntu).

## Working with other programs

Copy, cut and paste work both ways with other file managers. You can drag files in from them, and on Wayland you can drag files out as well.

Pictures get thumbnails without extra programs. Videos use `ffmpeg`, and PDFs use `pdftoppm` from Poppler. If your system has other thumbnail programs, Stowage uses those too.

## How your files are protected

- **Nothing is overwritten.** If a name is taken, you choose: keep both, skip, or replace. Replace moves the old item to the Trash first. Folders are replaced whole, not merged.
- **Deleting means the Trash.** There's no permanent delete. If a drive has no Trash, the item is left alone and you're told.
- **Copies appear when they're complete.** A copy, ZIP or unpacked archive that fails or is cancelled is removed.
- **Undo** covers copying, moving, renaming, new items, archives and Trash, for as long as the window is open. Undoing a copy moves the copy to the Trash.
- Moving to another drive removes each original only after its copy is safely written. An original that changed during the move is kept.

## Not there yet

- Dragging files out to other programs on X11
- Archives with a password
- Opening a file that's inside an archive without unpacking it
- Merging two folders with the same name
