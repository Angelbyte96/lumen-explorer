//! Named layouts: a window's tabs, each with its search, and the window's size,
//! kept in a `layouts` file beside the settings file and written the same way:
//! one `key = value` per line, unknown and broken lines skipped (and kept in
//! `layouts.bak` before a write). `layout = NAME` starts a layout and
//! `tab = PATH` one of its tabs.

use std::io;
use std::path::{Path, PathBuf};

use crate::config::{MIN_WINDOW, one_line, parse_window, write_whole};
use crate::i18n::tr;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub name: String,
    /// The window's inner size, unzoomed as the settings keep it.
    pub window: Option<[f32; 2]>,
    pub maximized: bool,
    /// Index in `tabs` of the tab on screen.
    pub active: usize,
    pub tabs: Vec<LayoutTab>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutTab {
    pub folder: PathBuf,
    pub filter: String,
    /// The folders listed all the way down (Ctrl+E); empty when not flattened.
    pub flat: Vec<PathBuf>,
}

/// What [`save`] did: the name as the file keeps it, whether it was there, and
/// how many tabs could not be kept.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    pub name: String,
    pub updated: bool,
    pub omitted: usize,
}

pub fn path(config: &Path) -> PathBuf {
    config.with_file_name("layouts")
}

/// A name as the file keeps it: one line, trimmed; `None` when nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The layouts in `text`, and whether it held something they do not keep.
/// Blank lines and `#` comments do not count.
fn parse(text: &str) -> (Vec<Layout>, bool) {
    let mut layouts: Vec<Layout> = Vec::new();
    let mut dropped = false;
    // Whether the lines read belong to the last layout, and to its last tab:
    // those under a broken `layout` or `tab` line must not join the one before.
    let (mut in_layout, mut in_tab) = (false, false);
    // The keys read for that layout and tab: a repeat replaces the one before.
    let mut seen: Vec<&str> = Vec::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for line in text.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        // A lone carriage return cannot be written back on one line.
        let Some((key, raw)) = line.split_once('=').filter(|_| !line.contains('\r')) else {
            dropped = true;
            continue;
        };
        let (key, value) = (key.trim(), raw.trim());
        if key == "layout" {
            in_tab = false;
            seen.clear();
            let name = clean_name(value);
            in_layout = name.is_some();
            dropped |= !in_layout;
            layouts.extend(name.map(|name| Layout { name, ..Layout::default() }));
            continue;
        }
        let Some(layout) = layouts.last_mut().filter(|_| in_layout) else {
            dropped = true;
            continue;
        };
        let kept = match key {
            "window" => {
                layout.window = parse_window(value);
                layout.window.is_some()
            }
            "maximized" => {
                layout.maximized = value == "true";
                matches!(value, "true" | "false")
            }
            "active_tab" => value.parse().map(|active| layout.active = active).is_ok(),
            "tab" => {
                in_tab = !value.is_empty();
                seen.retain(|key| *key != "filter");
                if in_tab {
                    layout.tabs.push(LayoutTab { folder: value.into(), ..LayoutTab::default() });
                }
                in_tab
            }
            "filter" | "flat" if in_tab => match layout.tabs.last_mut() {
                Some(tab) if key == "filter" => {
                    // Not trimmed: a space typed at its end is part of the search.
                    tab.filter = raw.strip_prefix(' ').unwrap_or(raw).to_owned();
                    true
                }
                Some(tab) if !value.is_empty() => {
                    tab.flat.push(value.into());
                    true
                }
                _ => false,
            },
            _ => false,
        };
        dropped |= !kept;
        if !matches!(key, "tab" | "flat") {
            dropped |= seen.contains(&key);
            seen.push(key);
        }
    }
    let read = layouts.len();
    layouts.retain(|layout| !layout.tabs.is_empty());
    dropped |= layouts.len() != read;
    for layout in &mut layouts {
        dropped |= layout.active >= layout.tabs.len();
        layout.active = layout.active.min(layout.tabs.len() - 1);
    }
    number_repeated_names(&mut layouts);
    (layouts, dropped)
}

/// A name that repeats one above it becomes "NAME (2)", "NAME (3)"..., so
/// every action hits its own layout.
fn number_repeated_names(layouts: &mut [Layout]) {
    for at in 1..layouts.len() {
        let name = &layouts[at].name;
        if layouts[..at].iter().any(|above| same_name(&above.name, name)) {
            let taken = |free: &String| layouts.iter().any(|other| same_name(&other.name, free));
            let free = (2..).map(|n| format!("{name} ({n})")).find(|free| !taken(free));
            layouts[at].name = free.expect("some number is free");
        }
    }
}

pub fn to_text(layouts: &[Layout]) -> String {
    let mut text = String::from("# Lumen layouts, written by Lumen. Edit them while Lumen is closed.\n");
    for layout in layouts {
        text += &format!("layout = {}\n", layout.name);
        if let Some([w, h]) = layout.window {
            // A tiling window manager can go under the least size, which is not read back.
            text += &format!("window = {}x{}\n", w.max(MIN_WINDOW[0]).round(), h.max(MIN_WINDOW[1]).round());
        }
        text += &format!("maximized = {}\n", layout.maximized);
        text += &format!("active_tab = {}\n", layout.active);
        for tab in &layout.tabs {
            let Some(folder) = one_line(&tab.folder) else { continue };
            text += &format!("tab = {folder}\n");
            if !tab.filter.is_empty() && !tab.filter.contains(['\n', '\r']) {
                text += &format!("filter = {}\n", tab.filter);
            }
            for root in tab.flat.iter().filter_map(|root| one_line(root)) {
                text += &format!("flat = {root}\n");
            }
        }
    }
    text
}

/// The layouts at `path`, none when there is no file. Any other read error,
/// or text that is not UTF-8, is returned, so the file is never written over.
pub fn load(path: &Path) -> io::Result<Vec<Layout>> {
    read(path).map(|(layouts, _)| layouts)
}

fn read(path: &Path) -> io::Result<(Vec<Layout>, bool)> {
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(parse(&text)),
            Err(_) => Err(io::Error::new(io::ErrorKind::InvalidData, tr!("the file is not UTF-8 text"))),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok((Vec::new(), false)),
        Err(err) => Err(err),
    }
}

/// Writes `layouts` to `path`. A file that held something the reading left out
/// is copied to `layouts.bak` first; if that fails, nothing is written.
fn write(path: &Path, layouts: &[Layout], dropped: bool) -> io::Result<()> {
    if dropped {
        std::fs::copy(path, path.with_extension("bak"))?;
    }
    write_whole(path, &to_text(layouts))
}

/// Keeps `layout`: over the one of the same name, which keeps its name and
/// place, or as a new one at the end. The file is read again first, so what
/// another window saved stays.
pub fn save(path: &Path, mut layout: Layout) -> io::Result<Saved> {
    let refused = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why.to_owned());
    layout.name = clean_name(&layout.name).ok_or_else(|| refused(tr!("A layout needs a name")))?;
    let omitted = keep_storable(&mut layout);
    if layout.tabs.is_empty() {
        return Err(refused(tr!("No open tab can be saved in a layout")));
    }
    let (mut layouts, dropped) = read(path)?;
    let at = layouts.iter().position(|kept| same_name(&kept.name, &layout.name));
    let saved = Saved { name: at.map_or_else(|| layout.name.clone(), |at| layouts[at].name.clone()), updated: at.is_some(), omitted };
    layout.name = saved.name.clone();
    match at {
        Some(at) => layouts[at] = layout,
        None => layouts.push(layout),
    }
    write(path, &layouts, dropped)?;
    Ok(saved)
}

pub fn delete(path: &Path, name: &str) -> io::Result<()> {
    let (mut layouts, dropped) = read(path)?;
    let Some(at) = layouts.iter().position(|kept| same_name(&kept.name, name)) else { return Ok(()) };
    layouts.remove(at);
    write(path, &layouts, dropped)
}

/// Leaves out the tabs whose folder does not fit on a line, as the session
/// does; `active` stays on its tab, or moves to the nearest one kept. Returns
/// how many were left out.
fn keep_storable(layout: &mut Layout) -> usize {
    let open = layout.tabs.len();
    let fits = |path: &PathBuf| one_line(path).is_some();
    let kept = layout.tabs.iter().enumerate().filter(|(_, tab)| fits(&tab.folder)).map(|(i, _)| i);
    let active = layout.active;
    // The tab itself, else the nearest; of two as near, the one after it.
    let nearest = kept.enumerate().min_by_key(|&(_, i)| (i.abs_diff(active), i < active));
    layout.active = nearest.map_or(0, |(at, _)| at);
    layout.tabs.retain(|tab| fits(&tab.folder));
    for tab in &mut layout.tabs {
        tab.flat.retain(fits);
    }
    open - layout.tabs.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(folder: &str, filter: &str, flat: &[&str]) -> LayoutTab {
        LayoutTab { folder: folder.into(), filter: filter.into(), flat: flat.iter().map(PathBuf::from).collect() }
    }

    fn layout(name: &str, folders: &[&str]) -> Layout {
        Layout { name: name.into(), tabs: folders.iter().map(|f| tab(f, "", &[])).collect(), ..Layout::default() }
    }

    fn names(path: &Path) -> Vec<String> {
        load(path).unwrap().into_iter().map(|l| l.name).collect()
    }

    fn file_in(name: &str) -> PathBuf {
        crate::fs::ops::tests::fresh_fixture(name).join("lumen/layouts")
    }

    #[test]
    fn the_file_sits_beside_the_settings() {
        assert_eq!(path(Path::new("/c/lumen/config")), Path::new("/c/lumen/layouts"));
    }

    #[test]
    fn several_layouts_come_back_as_saved() {
        let path = file_in("layouts-round-trip");
        assert_eq!(load(&path).unwrap(), [], "no file yet");
        let work = Layout {
            name: "Work = 2".into(),
            window: Some([1200.0, 800.0]),
            maximized: true,
            active: 1,
            tabs: vec![tab("/srv/my files", "report q3 ", &[]), tab("/home/u", "", &["/home/u/a", "/home/u/b"]), tab("This PC", "a=b", &[])],
        };
        let photos = layout("Photos", &["/media/p"]);
        assert_eq!(save(&path, work.clone()).unwrap(), Saved { name: "Work = 2".into(), updated: false, omitted: 0 });
        assert_eq!(save(&path, photos.clone()).unwrap(), Saved { name: "Photos".into(), updated: false, omitted: 0 });
        assert_eq!(load(&path).unwrap(), [work, photos], "a new one goes last");
    }

    #[test]
    fn broken_lines_and_layouts_with_no_tabs_are_skipped() {
        let text = "\u{feff}tab = /stray\nfilter = stray\nnonsense\n\
            layout = One\nfilter = no tab yet\nwindow = tiny\nmaximized = maybe\nactive_tab = 9\ncolor = red\ntab = /a\ntab = \nfilter = of the broken tab\nflat =\ntab = /b\n\
            layout = Empty\nwindow = 900x600\n\
            layout =   \ntab = /of-no-layout\n\
            layout = Two\nactive_tab = x\ntab = /c\n";
        let mut one = layout("One", &["/a", "/b"]);
        one.active = 1;
        assert_eq!(parse(text).0, [one, layout("Two", &["/c"])]);
    }

    /// A layouts file holding `bytes`, as written by hand or by another program.
    fn hand_written(name: &str, bytes: &[u8]) -> PathBuf {
        let path = file_in(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_repeated_name_is_read_as_a_free_one_so_each_row_is_its_own() {
        let text = "layout = Work\ntab = /1\nlayout = work\ntab = /2\nlayout = WORK\ntab = /3\nlayout = Work (2)\ntab = /4\n";
        let path = hand_written("layouts-repeated", text.as_bytes());
        assert_eq!(names(&path), ["Work", "work (3)", "WORK (4)", "Work (2)"], "no name the file already holds");
        let path = hand_written("layouts-repeated-two", b"layout = Work\ntab = /1\nlayout = work\ntab = /2\n");
        assert_eq!(names(&path), ["Work", "work (2)"]);
        assert_eq!(save(&path, layout("work (2)", &["/new"])).unwrap(), Saved { name: "work (2)".into(), updated: true, ..Saved::default() });
        assert_eq!(load(&path).unwrap(), [layout("Work", &["/1"]), layout("work (2)", &["/new"])], "the first is intact");
        delete(&path, "work (2)").unwrap();
        assert_eq!(load(&path).unwrap(), [layout("Work", &["/1"])]);
    }

    #[test]
    fn a_file_that_is_not_utf8_is_an_error_and_never_written_over() {
        let text = "layout = Diseño\ntab = /a\n";
        let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let latin1: Vec<u8> = text.chars().map(|c| c as u8).collect();
        for (name, bytes) in [("layouts-utf16", utf16), ("layouts-latin1", latin1)] {
            let path = hand_written(name, &bytes);
            assert!(load(&path).is_err(), "{name}");
            assert!(save(&path, layout("New", &["/x"])).is_err(), "{name}");
            assert!(delete(&path, "Diseño").is_err(), "{name}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
        }
    }

    #[test]
    fn what_the_reading_left_out_is_backed_up_before_a_write() {
        let good = "layout = Kept\nwindow = 900x600\ntab = /a\n";
        let extras = [
            "nonsense\n",
            "color = red\n",
            "tab = \n",
            "flat = \n",
            "window = tiny\n",
            "maximized = maybe\n",
            "active_tab = 9\n",
            "active_tab = x\n",
            "window = 800x600\n",
            "filter = a\nfilter = b\n",
            "tab = /c\rd\n",
            "layout = Empty\nwindow = 900x600\n",
            "layout = \ntab = /of-no-layout\n",
            "layout = Other\nfilter = no tab yet\ntab = /b\n",
        ];
        let mut cases: Vec<String> = extras.iter().map(|extra| format!("{good}{extra}")).collect();
        cases.push(format!("tab = /stray\n{good}"));
        for (n, old) in cases.iter().enumerate() {
            let path = hand_written(&format!("layouts-backup-{n}"), old.as_bytes());
            save(&path, layout("New", &["/x"])).unwrap();
            let backup = std::fs::read_to_string(path.with_file_name("layouts.bak")).unwrap_or_default();
            assert_eq!(&backup, old, "case {n}");
        }
        let path = hand_written("layouts-backup-delete", format!("{good}nonsense\n").as_bytes());
        delete(&path, "Kept").unwrap();
        assert!(path.with_file_name("layouts.bak").exists(), "a delete writes too");
    }

    #[test]
    fn a_file_read_whole_makes_no_backup() {
        let path = hand_written("layouts-no-backup", "\u{feff}# mine = yes\n\n   \n  # indented\nlayout = A\nmaximized = false\nactive_tab = 0\ntab = /a\nfilter = x\nflat = /a\nflat = /a/b\ntab = /b\nfilter = y\nlayout = a\ntab = /c\n".as_bytes());
        save(&path, layout("New", &["/x"])).unwrap();
        save(&path, layout("New", &["/y"])).unwrap();
        delete(&path, "A").unwrap();
        assert!(!path.with_file_name("layouts.bak").exists());
    }

    #[test]
    fn a_window_smaller_than_the_least_is_kept_at_the_least_and_read_back() {
        let path = file_in("layouts-small-window");
        save(&path, Layout { window: Some([400.0, 900.0]), ..layout("Tiled", &["/a"]) }).unwrap();
        save(&path, layout("Other", &["/b"])).unwrap();
        assert_eq!(load(&path).unwrap()[0].window, Some([480.0, 900.0]));
        assert!(!path.with_extension("bak").exists(), "Lumen's own file is read whole");
    }

    #[test]
    fn nothing_is_written_when_the_backup_cannot_be_made() {
        let old = b"layout = Kept\ntab = /a\nnonsense\n";
        let path = hand_written("layouts-backup-fails", old);
        std::fs::create_dir(path.with_file_name("layouts.bak")).unwrap();
        assert!(save(&path, layout("New", &["/x"])).is_err());
        assert!(delete(&path, "Kept").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), old);
    }

    #[test]
    fn a_name_is_cleaned_and_matched_in_any_case() {
        assert_eq!(clean_name("  My\twork\n ").as_deref(), Some("My work"));
        assert_eq!(clean_name(" \n\t "), None);
        assert!(same_name("Diseño Ñ", "DISEÑO ñ"));
        assert!(!same_name("work", "works"));
    }

    #[test]
    fn saving_a_name_that_exists_updates_it_in_place_and_keeps_its_name() {
        let path = file_in("layouts-update");
        for name in ["First", "Work", "Last"] {
            save(&path, layout(name, &["/old"])).unwrap();
        }
        assert_eq!(save(&path, layout(" wORK ", &["/new"])).unwrap(), Saved { name: "Work".into(), updated: true, omitted: 0 });
        assert_eq!(names(&path), ["First", "Work", "Last"]);
        assert_eq!(load(&path).unwrap()[1], layout("Work", &["/new"]));
    }

    #[test]
    fn deleting_takes_out_that_layout_alone() {
        let path = file_in("layouts-delete");
        for name in ["A", "B", "C"] {
            save(&path, layout(name, &["/x"])).unwrap();
        }
        delete(&path, "b").unwrap();
        assert_eq!(names(&path), ["A", "C"]);
        delete(&path, "gone").unwrap();
        assert_eq!(names(&path), ["A", "C"]);
    }

    #[test]
    fn a_tab_whose_path_does_not_fit_a_line_is_left_out_and_the_active_one_follows() {
        let path = file_in("layouts-unstorable");
        let folders = ["/a", "/bad\nname", "/c", " /spaced", "/e"];
        for (active, kept) in [(0, 0), (2, 1), (4, 2), (1, 1), (3, 2)] {
            let mut given = layout("L", &folders);
            given.active = active;
            given.tabs[2].flat = vec!["/c/in".into(), "/c/bad\n".into()];
            save(&path, given).unwrap();
            let read = load(&path).unwrap().remove(0);
            assert_eq!(read.tabs, [tab("/a", "", &[]), tab("/c", "", &["/c/in"]), tab("/e", "", &[])]);
            assert_eq!(read.active, kept, "active tab {active}");
        }
    }

    #[test]
    fn nothing_to_keep_is_refused() {
        let path = file_in("layouts-refused");
        save(&path, layout("Kept", &["/x"])).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(save(&path, layout("Empty", &[])).is_err());
        assert!(save(&path, layout("Unstorable", &["/a\nb"])).is_err());
        assert!(save(&path, layout(" \n ", &["/x"])).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_is_an_error_and_never_written_over() {
        use std::os::unix::fs::PermissionsExt;
        let path = file_in("layouts-unreadable");
        save(&path, layout("Kept", &["/x"])).unwrap();
        let before = std::fs::read(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (read, saved, deleted) = (load(&path), save(&path, layout("New", &["/y"])), delete(&path, "Kept"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read.is_err() && saved.is_err() && deleted.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
