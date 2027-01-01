# Lumen

A fast, lightweight, keyboard-first file explorer written in Rust with eframe/egui.

## Download

Lumen is free and open source (MIT). Download it from
[GitHub Releases](https://github.com/Angelbyte96/lumen-explorer/releases):

- `lumen-<version>-windows-x86_64-setup.exe`: the Windows 10/11 installer,
  from the release after v0.31.0 on. Run it; it needs no admin rights (see
  [Lumen Setup](#lumen-setup)).
- `lumen-<version>-windows-x86_64.exe`: Windows 10/11, a portable copy: run it
  from any folder.
- `lumen_<version>_amd64.deb`: Ubuntu 24.04 or later, Debian 13.
- `lumen-<version>-linux-x86_64.tar.gz`: any x86_64 Linux.

Every release file is built from this repository by the public "Release"
workflow in GitHub Actions ([`.github/workflows/release.yml`](.github/workflows/release.yml)).
See the [Code signing policy](#code-signing-policy).

## Build and run

```sh
cargo run                      # debug build, opens the current directory
cargo run -- /usr/bin          # open a specific folder
cargo build --release          # optimized, size-focused binary at target/release/lumen
LUMEN_LOG=1 cargo run          # print how long each folder listing takes
cargo test                     # unit tests (fixtures live in ~/pruebas-explorador)
```

Working from a remote session, `scripts/ui-sandbox.sh start` opens Lumen on a
virtual screen that an agent can look at and use (Linux; see the script's
header for what it needs).

## If Lumen closes by itself

Lumen writes an unexpected error (a Rust panic) to `crash.log`, beside the
settings file: `~/.config/lumen/crash.log`, on Windows
`%APPDATA%\lumen\crash.log`. Each entry has the date (UTC), the version, the
place in the code and the message. Attach it when you
[report the problem](https://github.com/Angelbyte96/lumen-explorer/issues):
nothing is sent by itself. The message may name one of your files or folders,
so read it first. At 512 KiB the log becomes `crash.old.log` and a new one
starts. A crash outside Lumen's own code (a graphics driver, for example)
leaves no entry.

## Lumen Setup

Lumen is installed for your user only: no admin rights on Windows, no sudo on
Linux. On Windows the installer does it (`lumen-<version>-windows-x86_64-setup.exe`);
on Linux Lumen installs itself. ☰ (F10) ▸ Lumen Setup shows the installed version
and folder and four switches. On Linux, Modify applies them. On Windows they
show what the machine has and are disabled: run the installer again to change
them, where they are its tasks.

| Switch | Windows | Linux |
|---|---|---|
| Desktop shortcut | `Lumen.lnk` on the desktop | `lumen.desktop` in the desktop folder, marked trusted |
| Set as default | folders, drives and Win+E open in Lumen (HKCU) | `inode/directory=lumen.desktop` in `~/.config/mimeapps.list`, and the D-Bus service `~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service` (see below) |
| Right-click entries | "Open in Lumen" on folders, drives and a folder's background | the Nautilus script "Open in Lumen" (right click ▸ Scripts) |
| Add to PATH | the install folder in your user `Path` | the link `~/.local/bin/lumen` |

Uninstall removes Lumen, its menu entry and every switch; your settings
(bookmarks, tabs) stay. On Windows, uninstall from Settings ▸ Apps or from Lumen
Setup, which starts the same uninstaller (or, for an install made by the old
PowerShell script, removes it itself). Turning Set as default off gives
folders back to the desktop's own file manager, or on Windows to the app that
opened them before. If Set as default was turned on with Lumen 0.23.2 or older
on Windows, run the installer: until then the Run dialog (Win+R) could open
folders in another app.

On Linux, "Show in folder" in browsers and editors (a download's folder icon
in Firefox, Zen or Chrome) does not use `inode/directory`: it calls
`org.freedesktop.FileManager1` on the session bus. Set as default installs a
D-Bus service file that starts `lumen --file-manager1` for it; that opens the
folder in a Lumen window with the file selected (`lumen <folder>
--select=<name>`) and leaves after 10 idle seconds. A file manager already
running keeps the name until it quits: if Dolphin's daemon holds it, run
`systemctl --user stop plasma-dolphin.service` once, or log out and in.

On Windows, Setup does not install or change anything itself. When Lumen is not
installed it says to download the file ending in `-setup.exe` and run it, and
**Open the download page** opens the latest release in your browser. When Lumen
is installed it shows the folder and the switches, with the same button and
**Uninstall**. The installer puts Lumen in `%LOCALAPPDATA%\Programs\Lumen`
(you can choose another folder), with a Start menu entry and an entry in
Settings ▸ Apps. Its first window asks for the language, Spanish or English.
Uninstalling asks you to close Lumen first if it is still open.

If you installed Lumen with the PowerShell script that older versions copied,
just run the installer: it moves that install to the new folder, repoints its
shortcuts (the taskbar pin and your copies too), `PATH`, folder default and
right-click entries, removes the old
`.exe` and its Settings ▸ Apps entry, and keeps your settings and tabs. The
switches that install had off stay unchecked.

The releases are not code-signed, so Windows SmartScreen may warn: More info ▸
Run anyway. Microsoft Defender has quarantined an unsigned Lumen that installed
itself (`Trojan:Win32/Bearfoos.A!ml`), which is why the installer does it now.
One try of the installer on a real Windows PC saw no detection in 25 minutes,
but it was inconclusive: the build expected to be flagged was not flagged
either. If Defender or SmartScreen blocks Lumen,
[report it](https://github.com/Angelbyte96/lumen-explorer/issues).

Updating on Windows: press **Check for updates** in Lumen Setup (see below), or download the newer `-setup.exe` and run it; it updates the
installed Lumen, closing it if it is open.

Updating on Linux: started from a newer copy while another Lumen is installed,
Setup offers **Install this copy (vX) over vY**. The button spins while it
installs and turns into a check, "Installed: reopen Lumen": close Lumen and open
it again.

The installed copy updates itself, on Linux and on Windows: in its Setup, **Check for updates**
asks GitHub for the latest release, and only when you press it. When there is
a newer stable version the button becomes **Update to vX**: pressing it
downloads the release (its `.tar.gz` on Linux, its `.exe` on Windows; with its percent), checks it against the
SHA-256 GitHub gives for it, checks that it starts, puts the new binary in place and starts Lumen
again with every tab, saying "Lumen was updated to X". A copy, a move or a
Tailscale send still running is finished first; the button says it is waiting. Lumen does not
restart either while a name is being typed or a question or a box is open. If a file operation
fails meanwhile, Lumen does not restart by itself: the error shows as usual, a
notice says the update waits in Lumen Setup, and the button there reads
**Restart to update**. If the update itself fails, the screen says why, the
installed Lumen stays as it was and the button can be pressed again. If the new
version cannot open its window, the previous one is put back and opens again,
saying why. A window
never replaces a binary other than the one it started from: if another window
or an install changed it meanwhile, it asks you to reopen Lumen. On Linux it needs the system's `tar`. The checksum comes from the same
place as the download, so it catches a damaged or swapped file, not a
compromised GitHub account: the releases are not signed. With the
`.deb`, apt owns the files, so a newer version offers **Open the download
page** instead (as it does on a machine that is not x86_64).

On Windows the button is there when Lumen was installed with its installer. The
running `lumen.exe` is renamed to `lumen.exe.old` and the new one takes its
place; the old one is deleted once no window runs from it. Shortcuts, the
`PATH` and the switches are not touched: to change those, run the installer
again. A Lumen installed by the old PowerShell script has no button: run the
installer once.

Options (Ctrl+,) has **Check for updates on startup**, off by default: on,
Lumen asks GitHub once when it starts, and only when there is a newer version
says "Lumen X is available. Update it from Lumen Setup." (a copy Setup offers
no update to asks nothing).

Lumen opens on Setup by itself only on its first start (before it has saved
any settings) when it is not installed; any other time, open it with ☰ (F10)
▸ Lumen Setup or `lumen --setup`.

To install a release:

- Windows: download `lumen-<version>-windows-x86_64-setup.exe` from the
  [releases page](https://github.com/Angelbyte96/lumen-explorer/releases) and
  run it; no admin rights. The plain `.exe` is a portable copy: it runs from
  where it is, and its first start opens Setup, which points to the installer.
- Linux: a downloaded program cannot be started with a double click, so the
  first start is from a terminal, once:

  ```sh
  tar xzf lumen-<version>-linux-x86_64.tar.gz
  ./lumen/lumen     # first start: opens Setup; Install copies it to ~/.local/share/lumen
  ```

  From then on Lumen is in the app menu.

Releases after v0.32.0 also carry `SHA256SUMS`. With it beside your download,
`sha256sum --check --ignore-missing SHA256SUMS` on Linux, or comparing it with
`Get-FileHash <file>` in PowerShell, shows whether the file arrived whole. It
comes from the same place as the files, so it is not a signature.

On Linux, Install never replaces another `lumen` already in the chosen folder:
it asks for another folder instead. Only Lumen's own install there is replaced,
by a newer one.

With the `.deb` (below) apt owns Lumen: Setup changes the switches but neither
installs nor uninstalls; it shows `sudo apt remove lumen` instead, and Add to
PATH is always on (`/usr/bin`). A `lumen` in `/usr/local` is not apt's: Setup
offers to install it like a download.

## Install from source (Linux)

```sh
scripts/install-desktop.sh             # build release, add Lumen to the app menu
scripts/install-desktop.sh --uninstall # remove it again
```

It shows each step as it goes and ends with `Done: Lumen <version> (<commit>)
is installed at ...`, the build you will get from the menu; a failed step ends
with `Lumen was NOT installed`.

No sudo: the binary goes to `~/.local/bin/lumen`, the menu entry to
`~/.local/share/applications/lumen.desktop` and the icon to
`~/.local/share/icons/hicolor`. Lumen then shows up as "Lumen" in the GNOME
app grid, and can be pinned to the dock.

Or, system-wide, the `.deb` of a release (built on Ubuntu 24.04: it installs
on Ubuntu 24.04 or later and Debian 13):

```sh
sudo apt install ./lumen_<version>_amd64.deb   # sudo apt remove lumen to remove it
```

It puts the binary at `/usr/bin/lumen`, with the same menu entry and icon.
To build one yourself from a release build:

```sh
scripts/build-deb.sh target/release/lumen <out dir>  # prints Built <out dir>/lumen_<version>_<arch>.deb
scripts/test-deb.sh "$(mktemp -d)"                   # checks the package, no root needed
```

A package built locally needs your system's glibc or newer.

The icon is `assets/lumen.svg`; after editing it, run
`python3 scripts/render_icon.py` (needs Pillow) to regenerate `assets/lumen.png`,
which the binary uses as its window icon, and `assets/lumen.ico`, which
`build.rs` puts into the Windows `.exe` so File Explorer shows it for the file.

## Windows

Every pull request and every push to `main` runs the "Windows build" workflow in
GitHub Actions, which runs the tests on Windows. On `main` it also keeps
`lumen.exe` as a download (Actions tab, open a run, Artifacts, `lumen-windows`);
to get one from another branch, run the workflow by hand on it (Run workflow).
The `.exe` needs no installer; double-click it to start Lumen. To check the code
compiles for Windows locally:

```sh
rustup target add x86_64-pc-windows-gnu
cargo check --target x86_64-pc-windows-gnu --all-targets
```

On Windows:

- Started without a folder, Lumen reopens the tabs of the last window you
  closed (a folder that is gone opens its nearest parent, else your user
  folder), never the working directory Windows hands apps (such as
  `C:\Windows\System32`). On Linux the app menu entry does the same
  (`lumen --restore`), and so does a double click on the program in a file
  manager (no terminal), while `lumen` from a terminal opens the folder it
  was started from. A folder given to Lumen always opens alone.
- Storage in the side panel lists local and USB drives with their free space;
  CD drives are left out. On Windows it also lists network drives (a mapped
  letter such as "Ubuntu (\\wsl$) (Z:)"), as Network Drive with their file
  system and space; one that cannot be read is listed without numbers. The
  drives are read in the background, so a share that is down or slow never
  stalls the window: its rows show once it answers, and the last rows stay
  meanwhile. On Windows a drive plugged in or ejected shows up (here and in
  This PC) within about a second; free space is read every 5 seconds.
- Files open as a double-click in File Explorer does: Windows asks before
  opening a downloaded file only when its type is dangerous (`.exe`, `.bat`…),
  not for a downloaded image or document.
- The window opens as you left it: maximized or not, and at the size it
  restores to (`maximized` and `window` in the settings file).
- Settings are saved in `%APPDATA%\lumen\config`. A settings file left by
  Lumen 0.1 in `%USERPROFILE%\.config\lumen\config` is moved there the first
  time; if it cannot be moved, Lumen keeps using it where it is.

On Windows and Linux, settings that this version does not know, such as a newer
Lumen's, stay in the settings file when Lumen saves it (after v0.32.0; older
versions drop them).

## Releases

Artifacts expire and need a GitHub login; a release is a public, permanent
download. To publish one, set `version` in `Cargo.toml`, commit, then push a
matching annotated tag:

```sh
git tag -a v0.1.0 -m "v0.1.0"
git push origin v0.1.0
```

The "Release" workflow tests on Windows and Ubuntu, builds
`lumen-v0.1.0-windows-x86_64-setup.exe`, `lumen-v0.1.0-windows-x86_64.exe`,
`lumen_0.1.0_amd64.deb` and `lumen-v0.1.0-linux-x86_64.tar.gz`, lists their
SHA-256 in `SHA256SUMS`, and creates the GitHub Release with them, a link to the code signing policy and notes generated
from the commits.
A tag that does not match `Cargo.toml`, or that is not annotated, fails without
publishing anything (`scripts/check-release-tag.sh` and
`scripts/check-annotated-tag.sh`, tested by `scripts/test-release-tag.sh`).

A pushed tag is never moved or deleted. If a release fails, fix the problem and
publish the next patch version (`v0.1.1`) instead of redoing `v0.1.0`.

## Code signing policy

Lumen's releases are not code-signed. SignPath Foundation declined the
application for free signing; Lumen may apply again. Until then Windows may warn
before running the installer or the `.exe`.

- Every release file is built from this repository by the "Release" workflow.
- Get them only from
  [GitHub Releases](https://github.com/Angelbyte96/lumen-explorer/releases).

Team roles (single-maintainer project):

- Committers and reviewers: [Angelbyte96](https://github.com/Angelbyte96).
  Every change reaches `main` through a pull request that must pass the
  Windows tests; pull requests from other people are reviewed by the
  maintainer before merging.

Privacy policy: this program will not transfer any information to other
networked systems unless specifically requested by the user or the person
installing or operating it. Lumen has no telemetry. It looks for a newer
version only when you ask: **Check for updates** in Lumen
Setup, or the option **Check for updates on startup**, which is off until you
turn it on. That is a plain HTTPS GET to GitHub (the API, and the release's file
when you press Update) that sends no identifier, only the program's name and
version (`lumen/<version>`); GitHub sees your IP address, as with any
download. Video
thumbnails use `ffmpeg`/`ffprobe` when installed on Linux, run locally on the
file shown.

## Keyboard shortcuts

These are the default keys. Change them in Options (Ctrl+,) ▸ **Keyboard Shortcuts**: click an action and press the new keys, **+** adds another key, **×** removes them, **↺** puts the default back. A key another action has is only moved if you confirm it. They are kept in a text file, `~/.config/lumen/keymap` (`%APPDATA%\lumen\keymap` on Windows), one `action = keys` line each, which you can also edit by hand; Lumen reads it again when its window gets the focus. The keys that move around (arrows, Enter, Tab, Backspace, Space, Esc...) are fixed. [Details, in Spanish](docs/features/options/shortcuts.md).

| Key | Action |
|---|---|
| ↑ / ↓ | Move selection (in Icons, to the card above / below; in List, along the column and on into the next) |
| ← / → | Tree view: → unfolds a folded folder, and on an unfolded one goes to its first child; ← folds an unfolded folder, and on a child goes to its parent folder. In Icons they go to the card on the left / right; in List to the column on the left / right; in Details they do nothing |
| PageUp / PageDown | Move 20 rows |
| Home / End | First / last entry |
| Shift+↑ / Shift+↓, Shift+PageUp / PageDown, Shift+Home / End | Select the range from where the selection started (also Shift+click) |
| Ctrl+A | Select every row shown (with text in the filter, only the rows it left) |
| Ctrl+click | Add a row to the selection, or take it out |
| Click below the rows (or beside the cards), or Esc with nothing else to undo | Unselect everything: the cursor stays on its entry with a dashed outline, and Delete, F2 or Enter do nothing until a click or an arrow selects again |
| Drag from below the rows, or from a row that is not selected outside its icon and name | Select every row the band touches; held near the list's top or bottom edge (or past it), the list scrolls, faster closer to the edge. Hold Shift as you start a band to add its rows to what is already selected, for several separate groups. In Icons and List, drag from the space around the cards: every card the band touches is picked, and near an edge the view scrolls (sideways in List) |
| Drag a row's icon or name, anywhere on a selected row, a card or a cell | Drag the selection (or that entry alone when it is not selected) onto a folder: a folder row or card, anything else in the list (a file, the gaps, the empty space: the folder on screen), a bookmark, place or disk in the side panel (not the Trash, nor a drive's `$Recycle.Bin` on Windows), or a tab. On the same disk it moves, onto another disk it copies; hold Ctrl to copy or Shift to move. The label by the pointer says what will happen; Esc cancels. Held near the list's edge it scrolls. On Wayland and X11, carried past the window's edge it becomes a drag to other apps: a file manager copies or moves the files, a browser upload page or a sandboxed (Flatpak) app gets them (through the document portal), a terminal or editor gets their paths or opens them; pressing Alt with the button held hands it over at once, so it lives through Alt+Tab to another app (inside Lumen the folders still light up and take it). On Windows, past the window's edge, or when you Alt+Tab to another app with the button held, it becomes a system drag, as from File Explorer: the files show by the pointer, a browser upload page (Google Photos, Drive) gets them, File Explorer moves them on the same disk and copies them onto another (Ctrl/Shift as there), Esc cancels |
| Drop files from another app (Wayland, X11, Windows) | They land on the folder under the pointer as a drag inside Lumen does (the folder lights and the label names it); on a file or the empty space, in the folder on screen. Ctrl/Shift held in the drag decide copy or move; without keys, the same disk moves and another disk copies. On Windows and X11, an app that only lets its files be copied (a browser's downloads) always gets a copy; Lumen moves the files itself, so the other app never deletes them (on X11 an app that only lets its files be moved is told the drop was not performed, never that a move finished, for the same reason) |
| Right click, Shift+F10, Menu key | The menu for the selection (a row outside it becomes the selection) or, below the rows, for the folder: type to search it ("sort size"), ↑/↓ to move, → / ← to open or close a submenu, Enter or a click to run, Esc or a click outside to close (a right click outside opens the menu of what is under it). On Linux, "Open With" lists the apps installed for the entry's type (as GNOME and KDE read them), launched with `gio launch`; "Open Terminal Here" starts $TERMINAL or the first terminal installed; "Properties" (Alt+Enter) opens the system's Properties dialog for the selection (Nautilus's, through D-Bus with `gdbus`, even with Lumen set as default), where an image shows its width and height; "Send with Tailscale", with only files selected, lists the devices of your tailnet that take files (the ones without a connection greyed, "(offline)") and sends the whole selection to the one you pick (Taildrop, with `tailscale file cp`), says "Sending to …" until it ends, and then "Sent to …" or shows Tailscale's error; it is not there while Tailscale is off or not installed; New ▸ creates a folder, an empty file or a copy of a file from your Templates folder (~/Templates, or its name in your language), never over an existing name, and starts renaming it. On Windows the menu holds the shell's own items, as File Explorer shows them (Open with, Send to, 7-Zip, PowerRename… whatever that PC has installed), with their icons, followed by Lumen's own; Cut, Copy, Paste, Delete and Rename there are Lumen's: the same clipboard, trash and in-place rename as its shortcuts. Right click on a side panel row (bookmark, place, disk or recent folder) opens the menu for that folder, not for the list's selection: Open, Open in New Tab, Copy Path and Add to / Remove from Bookmarks, and on Windows the shell's own items for it too (a USB drive shows Eject, Properties…) |
| Enter (or double click) | Enter folder / open file with the default app |
| Backspace | Erase the last filter character, or go to the parent folder when the filter is empty (holding it stops once the filter is empty) |
| Ctrl+L | Open the path box, centred on the window, with the current path selected (type a name to replace it): it lists what is in the folder typed so far, narrowed by the words you type, in any order ("tareas revision" finds "revision tareas.pdf"), with the matching letters highlighted, a name typed in full listed first, and the first match picked. Up/Down pick a row, Enter or a click opens it (a file in its app) or the typed path (`~` is your home; on Windows `C:` is the drive's top, and `C:Us` lists it narrowed to `Users`), Tab completes it, Ctrl+Enter opens it in a new tab (a file: its folder, with the file selected), Escape closes. A word with no path (`down`, no `/`) searches your places instead, folders and files, letters in order ("down" finds "Windows NT"), ignoring case and accents ("videos" finds "Vídeos"), marked, each with its folder; folders you visit often come first. On Linux it searches your home folder, the other disks and the network shares (NFS, SMB, SSHFS, and those opened in Files); on Windows every drive and network drive. System and program folders are left out (`/usr`, `/etc` and the rest of `/`; `Windows`, `Program Files`, `ProgramData`, `AppData`), and so are `node_modules`, `.git`, `target` and `.cache`. Nothing is scanned until you open the box, and the index is freed 5 minutes after you close it, so a window that is not searching uses no memory for it. It shows "Indexing…" with what it has found while that scan runs, and when the box opens an index still held is scanned again in the background if it is over 10 minutes old or Lumen created, renamed, moved, pasted or deleted something since. Clicking the empty part of the crumb bar does the same |
| F10 | Open the app menu (also ☰ in the top-left corner) with Go To focused: Go To opens the path box (as Ctrl+L), Options opens the [Options window](#options-and-color-schemes) (as Ctrl+,), Lumen Setup opens the [setup screen](#lumen-setup) (Esc or Back returns), Load Layout and Save Layout open the [layouts](#layouts) box; Commands is greyed, without a shortcut, until Lumen has it; the last line is the version. ↑/↓ move through the rows it has, Enter runs one, Esc or F10 again closes it (holding F10 down does not open and close it over and over). Hovering ☰ or the panel button beside it names its command and shortcut |
| Ctrl+, | Open the [Options window](#options-and-color-schemes) (also ☰ ▸ Options), centred on the window; while it is open the list reads no keys |
| Ctrl+B | Show / hide the side panel (also the panel button beside ☰) |
| Ctrl+T | Open the current folder in a new tab (also the + in the tab bar) |
| Ctrl+W | Close the tab (also its ×); the last tab stays open |
| Ctrl+Shift+T | Open the tab closed last again, in its place and with its filter, Ctrl+E, order, view, selected item and Back / Forward; again for the one before, up to 20. If its folder is gone, the nearest one left opens. Lumen forgets them when it closes |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+Shift+A | Open Search Tabs (also the ▾ button left of minimize), a box over the window that lists the open tabs, each with its folder icon, name, compact path (home shown as `~`) and how long ago it was used ("Now", "N min ago", "N h ago", "N d ago"; kept in memory only). The search field ("Search N tabs…") keeps the tabs whose name or path holds every word typed, in any case, those found by name before those found by path; ↑/↓ pick a row (starting on the active tab), Enter or a click switches to that tab, Escape (or Ctrl+Shift+A again) closes it; while it is open the list reads no keys |
| Alt+M | Minimize the window (also the first window button at the right end of the tab row) |
| F11 | Maximize the window, or restore it when it is maximized (also the second window button) |
| Tab / Shift+Tab | Move the keyboard focus through the window, a ring around the part that has it: ☰, the side panel button, each tab, +, ←, → (while they can go somewhere), ↑, the lock (saved view), ☆, the path bar and the folder menu's ⋮, then the side panel, then the list, then the view button at the bottom, and round again (the list's ring goes away with the first key or click on it, the list keeping the keys; after a click on a row, Tab goes to the first tab and Shift+Tab to the side panel). Enter or Space presses a focused button (Enter on the path bar opens the path box). The side panel works like a tree: ↑/↓ and Home/End move through the section titles and the items of the open sections, → opens a closed section (on an open title: goes to its first item), ← goes from an item to its title or closes the section, Enter opens the folder or opens / closes the section. The list's keys (arrows, Enter, Delete, typing…) act on the list only while it has the focus; Esc or a click on the list gives it the keys back. Ctrl, Alt and F-key shortcuts work wherever the focus is |
| Ctrl+D | Bookmark the current folder, or remove its bookmark (same as the ☆ button) |
| Ctrl+H | Show / hide hidden files (a dot name everywhere; on Windows also the hidden attribute, except the entries the system attribute protects: those need Show System Files) |
| Ctrl+E | Toggle subfolders: also list everything the subfolders hold, all the way down, sorted with the rest; each entry from a subfolder shows its folder dimmed after its name (`lumen.pdb > deps`); a click on that folder opens it with the entry selected, and the status bar counts every row. While the subfolders are read the status bar says "Listing subfolders… N items" (Esc stops it); a very big tree, such as a home folder, can take a while. With folders picked (Ctrl+click, Shift, Ctrl+A), only what those hold is added, or taken out again when they already are listed. Again with nothing picked, or opening another folder, lists the folder alone. Not on This PC or the Recycle Bin |
| F5 | Reload the open folder (subfolders listed or not), keeping the selection and the sort order; while subfolders are being listed it starts listing them again; on This PC and the Recycle Bin it reads the drives or the bins again |
| Alt+← / Alt+→ | Back / forward through visited folders |
| Mouse back / forward buttons | Back / forward through visited folders |
| Alt+↑ | Go to the parent folder, selecting the folder you came from (works with text in the filter) |
| Type text | Filter the list to names containing every typed word, in any order, ignoring case ("slides contenido" finds "Slides de contenido"); a name typed in full comes first; the matched letters are highlighted and the text is shown at the bottom left |
| Space | Open / close the preview panel (with text in the filter, Space starts another word) |
| Delete | Move the selected entries to the trash (asks once; Enter confirms, Esc cancels) |
| Shift+Delete | Delete the selected entries for good, without the trash (asks once: "This cannot be undone"; a link is removed, never what it points to) |
| F2 | Rename the selected entry in place (Enter to apply, Esc to cancel); does nothing with several selected. Characters a name cannot hold are not typed (`/` on Linux; `\ / : * ? " < > |` on Windows), and a pasted name keeps the rest |
| Ctrl+Shift+N | Create "New Folder" here and rename it |
| Ctrl+C / Ctrl+X | Copy / cut the selected entries, to paste in Lumen or in another file manager (cut ones are faded until pasted) |
| Ctrl+Shift+C | Copy the selected entries' paths as text, one per line (Copy Path); the text takes the place of any copied files on the clipboard |
| Ctrl+V | Paste what was copied or cut in Lumen or in another app into the current folder, one entry after another in the background; a name already there asks to Replace (Enter, the old one goes to the trash) or Skip (Esc) |
| Alt+Enter | On Linux, the system's Properties dialog for the selection (Nautilus's), as the right-click menu's "Properties": an image shows its width and height there |
| Alt+R | Count the selected folder: its size and how many folders and files it holds, all the way down (runs in the background; symlinks are not followed and other disks are not entered). Folders show `--` until counted; the result stays while you are in this folder |
| Ctrl+Plus / Ctrl+Minus, Ctrl+wheel | Move the view slider: Details, Tree, List, then icons that grow from M to L to XL (and back) |
| Ctrl+0 | Back to the Details view |
| Ctrl+F | Filter mode: letters go to the filter (a cursor shows in it) whatever Character Key Action says, until Esc or the filter is erased; Space still opens the preview first |
| Ctrl+Shift+F | Size every list column to fit the list's width, no sideways scroll (also in the header's right-click menu) |
| Esc | Clear the filter; with an empty filter, drop a multiple selection, then stop the Alt+R count, then stop listing the subfolders (Ctrl+E) and list the folder alone, then cancel the copy or move in progress with the entries still waiting, then forget a cut made in Lumen that is waiting to be pasted (it leaves the system clipboard too), then unselect as a click on the empty space does (holding it stops at the first thing it undid). Esc also drops a paste still waiting for another app's files |

### Layouts

A layout is a named set of tabs, each with its folder and its search (the filter, and the subfolders listed with Ctrl+E), plus the tab on screen and the window's size or maximized state (not its position).

- **☰ ▸ Save Layout** asks for a name ("Type a new or existing layout name to update") and lists the matching ones; a click fills the name in. A new name creates a layout; the name of one there is, in any case, updates it, and the button reads **Update** instead of **Save**. A tab whose folder cannot be written on one line (a line break in its name, or spaces at its start or end) is left out, and the notice says how many.
- **☰ ▸ Load Layout** lists them with how many tabs each holds: type to narrow, ↑/↓ and Enter or a click to load. The layout **replaces** the open tabs; the one on screen lists at once, the others when first shown. A folder that is gone opens its nearest parent without its search, and a notice says so. The window takes the saved size (90% of the screen on a side that does not fit), or is maximized. A copy or move that is running goes on.
- The layout last loaded or saved in the window is marked **Active** and has an update icon, which overwrites it with the open tabs. It is forgotten when Lumen closes: a restored session has no searches, so updating from it would erase the saved ones. The trash icon on any row deletes it, after asking.

Layouts are kept in a `layouts` file beside the settings file (`~/.config/lumen/layouts`; on Windows `%APPDATA%\lumen\layouts`), plain `key = value` lines like it, in UTF-8. If it cannot be read, or is not UTF-8, Lumen says so and never writes over it. If it holds something Lumen does not keep (an unknown or broken line, a layout with no tabs), the next change first copies the old file to `layouts.bak`, and writes nothing if that copy fails; blank lines and `#` comments do not count. A name that repeats one above it, edited by hand, reads as "Name (2)".

### Options

Ctrl+, (or ☰ ▸ Options) opens the Options window: a search box on top ("Select an option…"), then one row per option with its name, what it does in grey under it and its control on the right, and a footer with the keys ("Up Down to navigate · Enter to use · Ctrl+R to reset · Escape to dismiss"). Typing narrows the rows by their name and by words that point to them (`theme`, `color`, `palette`, `dark`, `light`, `system`, `font`, `scale`, `spacing`, `corner`, `tooltip`, `layout`, `scroll`, `wheel`, `letter`, `startup`, `tab`…); a search that matches nothing shows no rows; when the window is short the rows scroll. ↑/↓ pick a row, Enter (or a click) uses it, ←/→ step a row that holds a number (Font Size, Inspector Font Size, Spacing) while the search box is empty, and move the search's caret when it holds text, Escape closes the window. A row that differs from its default shows a reset icon (↺, "Restore default setting.") that puts the default back; Ctrl+R does the same for the picked row (or, in a list, for its option).

- **Language** (the first row) opens a list: **System** (the default) shows Lumen in Spanish when Windows' display language, or on Linux the first of `$LANGUAGE`, `$LC_ALL`, `$LC_MESSAGES` and `$LANG` that is set, is Spanish, and in English otherwise; **English** and **Español** pick one. Choosing one redraws the whole window in that language at once. The search finds the rows by their English and Spanish names and words (`language`, `idioma`, `tema`, `pestaña`…) in either language.
- **Color Scheme** opens the list of color schemes in the same window: the one in use is marked (•), choosing one applies it to the whole window at once, and Escape (or the back button ‹) returns to the rows. **Lumen** is the default and follows the system's light or dark appearance, as Lumen always has; every other scheme is a fixed light or dark palette: Sirius (light), Pollux, Eridanus, Regulus, Altair (light), **Dracula** (the official palette, as in VS Code), **Gentleman** (the pink of gentle-shell's Gentleman-Sexy theme on a dark plum instead of its black), **Space** (purple with lavender text) and **Aurora** (Gentle Shell's mint green on night blue). Every scheme, Lumen included, has a glass look: buttons and windows framed in a see-through accent, with rounder corners (there is no real blur); the fixed palettes also keep their buttons close to the panel's color. Sirius, Pollux, Eridanus, Regulus and Altair are Lumen's own palettes, named after stars.
- **System Light / Dark Scheme** is a switch ("Automatically adapt between light and dark color schemes based on system settings."). With it on, the Color Scheme row becomes two: **Light Color Scheme** (used while the system uses bright colors) and **Dark Color Scheme** (while it uses dark colors), each with its own list. Keep Lumen in both to get the default back.
- **Animated Backdrop** (off; listed only while a color scheme other than Lumen is in use, right after the color scheme rows): draws the scheme's moving scene behind see-through panels. Aurora's is Gentle Shell's: twinkling stars, three slow curtains of light and a glow on the horizon. Gentleman has falling pink petals; Dracula a violet night with a moon, fog and bats; Space a nebula with stars coming closer; Pollux embers over a fire; Eridanus a river of turquoise light; Regulus a starry sky with shooting stars; Sirius a bright star with turning rays; Altair leaves in the wind before a low sun. Off, the panels are opaque and nothing is drawn behind them. Highlighted rows and the active tab stay solid, so their text reads over the scene. Setup is never see-through.
- **Backdrop Motion** (the default **Smooth**; listed only while Animated Backdrop is on): how smoothly the scene moves, with Gentle Shell's four choices. **Fluid** draws up to 60 frames a second and uses more CPU, **Smooth** up to 20, **Calm** up to 12, and **Still** leaves one picture and costs nothing. The scene moves only while the window is focused and shown and **Animations** is on, and it rests after two minutes without a key or the pointer, until the next one. On battery Fluid and Smooth slow down to Calm; while the system saves power (Windows' battery saver, the low-power profile on Linux) it holds still. On a machine without graphics acceleration the drawing falls on the CPU: leave the backdrop off, or on Still, there.
- **Your own themes**: the scheme lists end with **Create a theme…**, which writes a small text file with the colors of the scheme in use, chooses it and opens its folder in a new tab, and **Open themes folder**. Save the file and the window changes at once. A theme needs three colors and Lumen mixes the rest:

  ```text
  name = Forest
  background = #101a14
  text = #e6f0e8
  accent = #68c38e
  ```

  The files are the `.txt` ones in `themes` beside the settings file (`~/.config/lumen/themes`; on Windows `%APPDATA%\lumen\themes`), and their themes are listed after the built-in schemes. A color that would be hard to read is made lighter or darker, and the end of the list says which one, along with anything wrong in a file; a file that breaks while you edit it keeps its last good colors. If the file of the theme in use goes away, Lumen's own colors show until it is back. Every key is in the [guide](docs/features/options/user-themes.md) (in Spanish).
- To add a built-in color scheme, with or without a scene, there is a [guide with a prompt for your coding agent](docs/features/options/new-scheme.md) (in Spanish).

After the color options come the appearance options, in this order:

- **Font** ("Default": egui's own font): the system-installed font name that is applied to the entire UI. The row opens a short list: **Default** first; then the families installed on this machine that Lumen offers for the interface, in order of preference — on Linux Inter, Noto Sans, Ubuntu, Ubuntu Sans, Cantarell, Roboto, Open Sans, DejaVu Sans, Liberation Sans, Fira Sans and Source Sans 3; on Windows Segoe UI, Segoe UI Variable Text, Arial, Calibri, Verdana, Tahoma, Trebuchet MS, Inter, Roboto, Open Sans and Noto Sans — the first ten of them that are installed (a family matches in any case and is named as installed); then the families you added (`×` takes one off the list and the row goes back to Default if it was the one in use); then the family in use, even when it is none of those; and last **Add custom font…**. The one in use is marked (•), and ↑/↓/Enter/Escape work as in the other lists. **Add custom font…** opens another section of the same window: its own search over every installed family the short list does not name (a substring, in any case), where choosing one adds it to the row's list, applies it at once and goes back to the short list with it marked; Escape (or ‹) goes back without adding. Choosing a family applies it at once, loaded off the UI thread; its reset icon (or Ctrl+R) puts Default back and keeps the families you added; the first frames after a start keep egui's font until the saved one is read, and a family that is not installed anymore keeps its line (so it can be taken off) while a saved one that cannot be loaded falls back to egui's fonts without a word. The families are read once, in the background, the first time a list opens (it says "Loading fonts…" until they arrive) and kept for the session.
- **Font Size** (the default 10; a stepper "− n +" from 6 to 16): the scale of the whole interface, a tenth of Lumen's usual size per step. It uses egui's zoom, so text, icons, rows and panels grow together; the buttons (or ←/→ on the picked row, with an empty search) stop at either end. As in File Pilot, this is the size of everything, not only of a list.
- **Inspector Font** ("Default": egui's own monospace font): the system-installed font used when previewing text contents in the inspector; the same list as Font, offering the monospace families first (JetBrains Mono, Fira Code, Cascadia Code, Cascadia Mono, Consolas, Source Code Pro, Hack, DejaVu Sans Mono, Ubuntu Mono, Noto Sans Mono and Liberation Mono, the first ten installed) and keeping its own added families; its reset icon (or Ctrl+R) puts Default back and keeps them.
- **Inspector Font Size** (the default 13, egui's own monospace size; a stepper "− n +" from 6 to 24): the size, in points, of the text a previewed text or code file shows in the inspector. Only that text changes: the panel's other lines keep the interface's size.
- **Spacing** (the default 4; a slider from 0 to 10): the space between the items of a list, three quarters of a point per step, so the default gives the 3 points egui has always used in Lumen. It leaves the gap across (→) as it was.
- **Animations** (on): new popups, view scrolling and the text cursor's blink; off, popups appear at once, scrolling is instant and the cursor stays still.
- **Round Corners** (on): rounds the corners of popups, buttons, selections, tabs and the rows Lumen paints itself; off, everything is drawn square.
- **Show Tooltips** (on): the hints shown over files, folders and interface elements; off, no tooltip shows at all.
- **Inspector Layout** (the default **Auto**): where the preview panel opens. **Horizontal** keeps it to the right of the list, **Vertical** puts it below, and **Auto** picks Horizontal while the list and the inspector share a space wider than it is tall and Vertical otherwise. Either side drags to resize it.

Every one of them applies at once, as the color schemes do. Their ranges (Font Size 6–16, Inspector Font Size 6–24, Spacing 0–10) are Lumen's own for now: File Pilot keeps its own in its code, not in its strings, so they are worth replacing once they are known.

After the appearance options come the behavior options, in this order:

- **Scroll Beyond Last Item** (off): lets the Details, List and Icons views scroll about one view past the last item.
- **Reverse Scroll Direction** (off): turns the wheel and touchpad scroll around in every view; Ctrl+wheel zoom keeps its direction.
- **Character Key Action**: what a letter typed without Ctrl or Alt does. **Type In Filter** (the default) types it into the filter; **Select Typed Item** selects the first entry whose name starts with what you type quickly (a pause of 1 s starts over; pressing the same letter again goes to the next entry starting with it); **Trigger Hotkey** leaves letters to hotkeys, and Lumen has no single-key hotkeys yet, so they do nothing. Space works as before in every mode, and Ctrl+F sends letters to the filter in every mode until Esc.
- **Load On Startup**: what a window opens when no folder is given to it. **Last Session** (the default) reopens the tabs of the last window closed, **Home** your home folder, and **Folder: …** the folder of the current tab when you chose it (a folder that is gone gives its nearest parent). A folder passed to Lumen, or Lumen started in a terminal on Linux, still opens that folder.
- **Check for updates on startup** (off): once when Lumen starts, asks GitHub whether there is a newer version and, if so, says so in the status bar; nothing is downloaded (see [Lumen Setup](#lumen-setup)). Off, Lumen asks nothing unless you press **Check for updates**.
- **New Tab Show**: where Ctrl+T's new tab opens. **Current** (the default) the folder you are in, **Home** your home folder, **Root** `/` on Linux and This PC on Windows. Open In New Tab from a menu still opens what it names.
- **Display Compact Paths** (on): inside your home folder the crumbs start at it, named after it (`angelbyte › Descargas`, as File Pilot trims `C:\Users\John\Projects` to `John › Projects`); off, every path is shown from the root (`/ › home › angelbyte › Descargas`, `C: › Users › …` on Windows).
- **Display Path Breadcrumbs** (on): after you go up, the crumbs keep the subfolders you came from, dimmed after the current folder (bold) and clickable: from `Descargas › fotos › 2024`, going up to `Descargas` still shows `fotos › 2024`. Each tab keeps its own trail while you stay on it; entering another folder below or going elsewhere starts a new one. The trail lasts until Lumen closes.
- **Show File Extension** (on; also **File Extensions** in the folder menu ⋮): off, the Details, List, Icons and Tree views and the preview's folder table draw a file's name without its extension (the last dot and what follows it: `photo.jpg` reads `photo`, `archive.tar.gz` reads `archive.tar`). Folders, dot files such as `.bashrc` and names ending in a dot keep the whole name; renaming, the path box and dialogs still use it whole.
- **Show System Files** (off; Windows only; also **System Files** in the folder menu ⋮): Windows marks some of its own entries with both the hidden and the system attribute, which File Explorer calls protected ones (`System Volume Information`, `pagefile.sys`). With this off they are left out of the Details, List, Icons and Tree views, the flat view (Ctrl+E), the preview's folder table, the path box (Ctrl+L) and the search, even with Ctrl+H on. With it on they behave as hidden entries: shown and counted only while Ctrl+H is on. An entry with only the system attribute is shown as usual. On Windows, an entry with the hidden attribute is hidden exactly like a dot file (Ctrl+H, dimmed, counted); Linux and macOS read no attributes and keep the dot rule.

The choices are saved as soon as they change in the settings file (`color_scheme`, `system_scheme`, `light_scheme`, `dark_scheme`, `animated_backdrop`, `backdrop_motion` (`fluid`, `smooth`, `calm` or `still`), `font`, `font_size`, `inspector_font`, `inspector_font_size`, `inspector_layout` (`auto`, `horizontal` or `vertical`), `spacing`, `round_corners`, `animations`, `show_tooltips`, `overscroll`, `reverse_scroll`, `character_key_action`, `load_on_startup`, `new_tab_show`, `language` (`system`, `english` or `spanish`), `show_file_extension`, `show_system_files`, `compact_paths`, `path_breadcrumbs`, `check_updates`; only what differs from the default). A number outside its range is read as the nearest end of it. The families added to the font lists are one `custom_font` (Font) or `custom_inspector_font` (Inspector Font) line each, written only while the list has them and merged like `bookmark`: what another Lumen window added meanwhile is kept.

Each tab keeps its own folder, history, filter and selection; a tab is reloaded when you come back to it.

Lumen draws its own title bar, the same on Windows and Linux: the tab row is it. Drag the empty space after the tabs to move the window, double-click it to maximize or restore the window, and drag the window's edges and corners to resize it (not while it is maximized). The tab row ends with a ▾ button (Search Tabs, Ctrl+Shift+A; not on the Setup screen's bar) and three thin window buttons: minimize (Alt+M), maximize or restore (F11) and close (Alt+F4, the system's own shortcut; the button turns red under the pointer). Hovering one names its command and shortcut ("Cmd: Minimize Window [Alt+M]"). They are not Tab stops, they work on the Setup screen's bar too, and Alt+M and F11 work wherever the focus is. With many tabs the tabs scroll and the buttons stay.

The side panel on the left (the panel button beside ☰, or Ctrl+B, shows or hides it with a short slide; dragging its edge resizes it) lists your **Bookmarks** (right-click one for its menu, where "Remove from Bookmarks" removes it), **Places** (on Windows **This PC** first, then home, Desktop, Downloads, Documents, Music, Pictures and Videos as named on your system, and the **Recycle Bin** last; on Linux the Trash instead), **Storage** (mounted disks with a bar showing how full they are; hover a disk for its free space) and **Recents** (the last 10 folders you visited in Lumen). Right-click any row of the panel for its menu (open it, open it in a new tab, copy its path, bookmark it; on Windows also the shell's own items, such as Eject for a USB drive). Nothing inside the Trash can be trashed again. While the Trash (or, on Windows, the Recycle Bin) is on screen, an **Empty Trash** button at the right end of the toolbar deletes everything in it for good, after asking; on Linux it also removes the trash's records (`Trash/info`) and its size cache, and an entry that cannot be deleted keeps its record, so it can still be restored. It is greyed out while the trash is empty.

The **⋮** at the right end of the toolbar (after Empty Trash when that shows; hover: "Folder options") opens a menu for the folder on screen: Toggle Subfolders (Ctrl+E), Preview Panel (Space), New Tab (Ctrl+T), Close Tab (Ctrl+W), Hidden Files (Ctrl+H), File Extensions and, on Windows, System Files. Each row does what its shortcut does and shows it on the right; Toggle Subfolders, Preview Panel, Hidden Files and File Extensions have a box, filled while they are on, and so does System Files on Windows. Open Console opens the system's terminal in the folder (on Linux as "Open Terminal Here": $TERMINAL or the first terminal installed; on Windows, Windows Terminal, else PowerShell) and Open File Explorer opens it in the system's file manager (on Linux the first file manager registered for folders that is not Lumen, such as Files on Ubuntu, even with Lumen set as default; an editor that opens folders, such as VS Code, is skipped; on Windows, File Explorer). Close Tab is greyed with a single tab; Toggle Subfolders, Open Console and Open File Explorer on This PC and the Recycle Bin; Open Console and Open File Explorer in the Trash too. Enter or Space on the focused ⋮ opens the menu on its first row; ↑/↓ move through the rows, Enter runs one, Esc closes it.

On Windows, **This PC** opens a view of the drives the side panel's Storage lists (network drives included, as Network Drive), with their Name, Type (Local Disk, Removable Disk, Network Drive...), File System, Free Space, Size and Percent Full (a bar). Click a drive to select it, double-click it or press Enter to open it, and right-click it (or press the Menu key) for its menu, with Eject for a USB drive. Its headers work like the list's: click one to sort by it (click again to reverse; the arrow shows the order), drag a header border to resize a column (double-click it to fit the column on its left), and right-click a header, or press Ctrl+Shift+F, to size one column or all of them to fit (all of them inside the width of the view, sharing the room over the columns as the list does; Size is right-aligned, Free Space stays on the left so the two do not read as one). The columns also fit the view by themselves when it opens and when the window is resized, until you drag a border or size a single column; Size All Columns To Fit gives that back. The sort and the widths last until you quit. Back and forward come back to it, and the crumbs and the tab say "This PC".

On Windows, the **Recycle Bin** place opens a view of what your account has recycled on every drive Storage lists, under the names the entries had: Name, Original Location (the folder each came from), Type (as in the list: Folder, "PNG file"...), Date Deleted and Size. It reads each drive's `$Recycle.Bin` (your own SID's folder) in the background whenever you open it, come back to it or click its place again. Click an entry to select it, Ctrl+click to add or remove one and Shift+click (or Shift+arrows, Ctrl+A) to take a range; the headers sort, resize and fit as in This PC, including the automatic fit (when the room is short, Name shrinks first, then Original Location, cut with "…"; Type, Date Deleted and Size stay whole; Size is right-aligned) (the view starts with the latest deleted first). Right-click the selection (or press the Menu key) for **Restore**, which puts the entries back where they were (the folder is made again if it is gone, and a name already taken is never overwritten: the entry comes back as "name (restored)", "name (restored 2)"...), and for **Delete Permanently**; Delete or Shift+Delete asks the same question ("This cannot be undone"). Errors show in the red line. Entering an entry opens nothing, and nothing can be dropped, pasted or created there.

The toolbar has back, forward and up buttons, the bookmark star and the current path as crumbs (`angelbyte › Descargas`): click a crumb to go there. Inside your home folder the crumbs start at it; elsewhere they start at `/` (Display Compact Paths in Options; off, they always start at `/`). After going up, the folders you came from stay after the current one, dimmed (Display Path Breadcrumbs).

The list and the folder preview show Name, Type, Date Modified, Folders, Files and Size (the list with a faint line between the column headers; the row under the pointer, in the list, This PC, the Recycle Bin and the side panel, is lit in a see-through cyan). Click a header to sort by that column; click it again to reverse. Folders always stay on top; counted folders sort by their totals. Drag the border between two headers to resize a column (every column keeps its own width, the last one stretches to the list's edge, and columns wider than the window scroll sideways), or double-click it to fit the column on its left to its content, like Size Column To Fit; the widths are saved. Right-click a header for Shift Column Left / Right (past hidden columns), Size Column To Fit, Close Column (also a middle click on the header), Size All Columns To Fit (Ctrl+Shift+F: when every shown column fits, each gets the width of its content and the room left is shared over all of them in proportion to it, instead of going all to Name; otherwise Type and Date Modified keep their full width, Folders, Files and Size shrink, and Name takes the rest, long names and headers cut with "…", so nothing scrolls sideways), Restore Default Columns (default widths and order, every column shown) and a checkbox per column to show or hide it; Name is always shown. Hidden columns and the order are saved too.

Lumen has six views, picked with the view button at the bottom right (hover or click it; drag its knob or click a name) or with Ctrl+wheel and Ctrl+Plus / Ctrl+Minus: **Details** (0%, the table), **Tree** (10%), **List** (20%: icon and name in columns filled top to bottom, folders in their own columns first, scrolling sideways) and **M / L / XL Icons** (30%, 65%, 100%: a grid of cards with the icon, the name and the size, folders on their own rows first). In the Icons views images (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF, SVG, HEIC and AVIF) show their own picture and videos a frame of theirs (see the preview panel below for where frames come from), and each folder shows what it holds sticking out of it: its first file's picture, or a sheet with that file's type icon, or blank sheets when it holds only folders (hidden files are left out); pictures and folder contents are read in the background, only for the cards on screen. From M to XL it is one view whose icons grow smoothly with the slider, easing to each new size in a moment, and the cards slide to their new place when a different number of them fits in a row (a window resize alone just reflows them); the other steps are separate views and switch with a short fade. Each tab shows its own view.

Each folder opens with its saved view and sort order, or with the default. The lock button after ↑ opens "Saved view settings": **None** (the folder has no rule of its own), **This folder** (save the view and order shown for this folder alone) and **This folder and subfolders** (also for every folder below it that has no rule of its own; the menu names that folder when you are in one of them). While a rule covers the folder the lock is bright, and changing the view or the order there updates that rule. In a folder with no rule a change lasts only that visit: the next folder without a rule opens with the default again. **Set as default** makes the view and order shown the default; it is greyed when they already are.

The Tree view (10% on the view slider) is the same table with a chevron before each folder (`>` folded, `v` unfolded): click it, or press → / ←, to show what the folder holds right in the list, one step deeper, without entering it. The folder is read in the background; one that cannot be read shows nothing under it. What is unfolded follows the list's sort and Ctrl+H, is not touched by the filter (a folder the filter hides takes its children with it), is read again when the folder changes on disk, and is forgotten when you enter another folder or leave the Tree view. Click, Ctrl+click, Shift+click, the band, Delete, F2, Ctrl+C / Ctrl+X, the right-click menu, Alt+R and Space work on the children too, on their own paths; Enter or a double click on a folder still enters it.

Rows show the system's icons. On Windows, the shell's (a program's own icon, its type's program icon for other files). On Linux, your desktop's icon theme, as Nautilus and Dolphin show it: the theme GNOME names in its settings (KDE: kdeglobals), then the themes it inherits and hicolor, picking each file's icon by its type (from its extension, through the system's MIME tables) and special folders' own (Downloads, Documents…); PNG and SVG icons alike. Lumen's own drawn icons show until the theme's arrive, or when the theme has none. The side panel shows the same icons on Windows; on Linux the theme's one-colour (symbolic) icons in the text colour, as Nautilus does: home, Desktop, Downloads, Documents, Music, Pictures, Videos, the trash, disks, and a folder for bookmarks and recents.

Lumen deletes permanently only with Shift+Delete, after asking: Delete moves entries to the system trash, and renaming or pasting onto an existing name asks first and sends the old entry to the trash.

Copy, cut and paste share the system clipboard on Windows and Linux (Wayland and X11): what you copy or cut in Lumen pastes in File Explorer, Nautilus and other file managers, and Ctrl+V in Lumen pastes the files copied or cut there (Dolphin's cuts arrive as copies). Whoever copied last wins: after copying text anywhere (Copy Path too) there are no files to paste. A cut made in another app is not faded and Esc does not cancel it; Lumen moves those files itself. Only files on this computer paste. Ctrl+V pressed while another app's files are still arriving pastes once they do, into the folder you pressed it in; if something else takes the clipboard first, that paste is dropped and Lumen says so. A held Ctrl+V pastes files once. A clipboard manager that keeps putting back a cut already pasted has it emptied again twice and is then left alone; there is nothing to paste from it. On Linux, closing Lumen loses what it had copied or cut there: other apps cannot paste it any more. Pasting into the same folder creates "name (copy)", "name (copy 2)"... Cut + paste moves: a rename on the same disk, or a copy followed by moving the original to the trash across disks. Copies and moves run in the background with their progress floating at the bottom right; cancelling keeps what was already copied and removes the half-written file.

The preview panel follows the selection (where it opens is Inspector Layout in the Options window: to the right, below, or the side the room favors); a folder shows its contents, text and code files show their first 256 KB as plain text (in the monospace family and size Inspector Font / Inspector Font Size choose), images (PNG, JPEG, WebP, GIF, BMP, ICO and TIFF; a GIF shows its first frame) are shown scaled to fit (files up to 50 MB, and pictures that would need more than 192 MB of RAM are skipped), SVG files are drawn by Lumen started again as a helper process, limited to 512 MB and 10 seconds, so a file that asks for too much only stops the helper, without the images they link or embed (one that uses filters, such as blurs or shadows, or that the helper cannot draw keeps its type icon in the Icons views, and the panel says it cannot preview it), HEIC and AVIF photos are decoded by `heif-thumbnailer` (libheif) on Linux, which the panel asks you to install if it is missing, and by Windows itself on Windows (with its HEIF and AV1 extensions; without them they have no picture), PDFs show their first page (drawn by `pdftoppm` from poppler-utils on Linux, which the panel asks you to install if it is missing; on Windows by Windows' own PDF renderer, no PDF app needed), videos (mp4, m4v, mkv, webm, mov, avi, wmv, flv, mpg, mpeg, 3gp, ogv) show a frame from a tenth of the way in, past a black or fading start (taken by `ffmpeg` on Linux, which the panel asks you to install if it is missing, with the video's size in pixels; on Windows the same thumbnail File Explorer shows, whose frame Windows picks, so a video whose format Windows cannot play has none), and anything else shows its size, kind and date. Previews load in the background, and special files such as pipes are never opened.

The open folder reloads by itself when something changes on disk, keeping the selection and the sort order; with subfolders listed (Ctrl+E), a change inside them is picked up too, for up to 5,000 folders: only the folders that changed are read again, in the background, and a new folder is listed with what it holds, so it does not list every subfolder again (F5, or a very large change at once, does). A change in a subfolder already read while they are still being listed shows once the listing is done. Past 5,000 folders the view is listed but does not reload by itself, and the status bar says so (press F5 to reload it).

Settings are kept in `~/.config/lumen/config` (or `$XDG_CONFIG_HOME/lumen/config`; on Windows `%APPDATA%\lumen\config`): bookmarks, the default sort order and view (`sort = name asc`, `view = 0`-`100`, the slider's percent), each folder's saved view (`folder_view = <folder|tree> <view> <sort column> <asc|desc> <path>`), Ctrl+H, whether the side panel and the preview are open, and the window size. They are written as soon as they change (the window size when Lumen closes). It is a plain `key = value` file; lines Lumen does not understand are ignored. If the file exists but cannot be read, Lumen says so and saves nothing that session, so the file is never overwritten. With two Lumen windows open, each one writes only what it changed, so neither loses the other's bookmarks or saved views. The folders of the open tabs are saved when a window closes (`tab = …` and `active_tab = …`): the last window closed is the one reopened. The folders you visit are scored for the quick jump and saved when a window closes too (`visited = <score> <time> <path>`, at most 200): each visit adds one and the score halves every two weeks.

Two islands float at the bottom of the list. The left one holds the filter ("Filter 9 files…" while empty, with a text cursor after the typed text). The right one holds how many rows are selected and their total size ("5 selected · 12.4 MB"; folders add their size once counted with Alt+R, and "+ 2 folders" tells the ones not counted yet) while you pick several, the folders shown, the selected row out of the rows shown ("1/9"; hover it for the item count and how long the last listing took), and the view button: its icon, name and percent. Hovering or clicking the view button opens the six views beside a slider (click a name or drag the knob); it closes when the pointer leaves it. Loading, copies, counts, notices and errors float above the right island while there is one; a notice ("Path copied") or an error goes away after 4 seconds.
Listing always runs on a background thread, so the window never freezes.
