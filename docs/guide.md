# Using Stowage

## Getting around

Start typing to filter the folder you're in. Enter opens the best match, and Escape clears the filter. Turn on the subfolder button next to the filter (Ctrl+Shift+F) to search everything below the folder.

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
| F9 | Show or hide the sidebar |
| Alt+Shift+Home | All drives, and how full they are |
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

With the mouse, drag a tab to the edge of a pane to split it, middle-click a folder to open it in a new tab, and drop files on any pane, folder or place in the sidebar. Files dropped on the Trash go there straight away.

The lock button keeps a tab at its folder. Whatever you open from a locked tab gets a tab of its own.

The tabs take the place of the title bar. Drag an empty part of them to move the window, or double-click it to maximise. To have your desktop's title bar instead, turn it on in Settings, under Look.

## The sidebar

Click a heading to fold it. **Recent** lists folders and files you opened, apart from the ones that already have a place or bookmark. To empty it, turn off "Remember visited folders and closed tabs" in Settings. The button next to a folder's path bookmarks it.

## Using it instead of your old file manager

Open Settings and press **Make it the default file manager**. Folders then open with Stowage, and so does "show in folder" in browsers and other programs. **Go back to the old one** undoes both.

If you move the program to another folder later, press the button again. Your old file manager can keep answering "show in folder" for as long as it's open.

Shortcuts of the desktop itself stay as they are. On Plasma, Meta+E opens Dolphin until you change it in System Settings, under Shortcuts.

## Views

The button at the bottom right, named after the view you're in, sets the view, the order and the grouping. It applies to every folder unless you choose "Just this folder" or "This folder and everything inside it" in the same menu. Grouping works in the list and icon views.

In a list or tree, click a heading to sort by it, drag the line between two headings to change their widths, and right-click a heading to choose the columns. The funnel next to **Type** hides the kinds of files you don't want to see. Narrow windows leave out the least useful columns.

At the bottom, "6/9" means that six of nine are shown: the others are hidden or filtered out. The percentage is how far down the list you are. Folder sizes are only worked out if you turn on "Show how much is in each folder" in Settings.

## Colours, icons and font

On KDE Plasma these come from your System Settings, and change when you change them there. On other desktops Stowage follows light or dark and the accent colour. You can also choose your own colours in Settings.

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
- **Deleting means the Trash.** If a drive has no Trash, the item is left alone and you're told. The only thing that deletes for good is "Empty the Trash", which always asks first. Files that were put in there without a note of where they came from stay, and you're told.
- **Putting things back.** Open the Trash, right-click an item and choose "Put back from the Trash". If something has taken its name since, nothing is changed.
- **Copies appear when they're complete.** A copy, ZIP or unpacked archive that fails or is cancelled is removed.
- **Undo** covers copying, moving, renaming, new items, archives and Trash, for as long as the window is open. Undoing a copy moves the copy to the Trash.
- Moving to another drive removes each original only after its copy is safely written. An original that changed during the move is kept.

## Not there yet

- Dragging files out to other programs on X11
- The Trash in the sidebar only shows what was deleted from the drive your home folder is on. Emptying it covers every drive
- Network addresses such as `smb://`. Shares that are already mounted work like any folder
- Archives with a password
- Opening a file that's inside an archive without unpacking it
- Merging two folders with the same name
