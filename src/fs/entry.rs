use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::i18n::tr;

/// An entry's own Windows attributes, as `(hidden, system)`: the two the
/// listing, the tree and the search care about. Both false off Windows.
pub type Attributes = (bool, bool);

/// FILE_ATTRIBUTE_HIDDEN: hidden exactly like a dot file.
#[cfg_attr(not(windows), allow(dead_code))]
pub const ATTRIBUTE_HIDDEN: u32 = 0x2;
/// FILE_ATTRIBUTE_SYSTEM: hidden too when FILE_ATTRIBUTE_HIDDEN is set.
#[cfg_attr(not(windows), allow(dead_code))]
pub const ATTRIBUTE_SYSTEM: u32 = 0x4;

/// One row in the file list. Built once per listing; the UI never touches the disk.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// `None` for directories and for entries whose metadata could not be read.
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub hidden: bool,
    /// The Windows system attribute: with `hidden` it makes a protected entry.
    #[cfg_attr(not(test), allow(dead_code))]
    pub system: bool,
}

impl Entry {
    /// "Folder", "PNG file", or "File" when there is no extension.
    pub fn kind(&self) -> String {
        kind_of(&self.path, self.is_dir)
    }
}

/// "Folder", "PNG file", or "File" when there is no extension, for any path.
pub fn kind_of(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return tr!("Folder").into();
    }
    match path.extension().map(|e| e.to_string_lossy()) {
        Some(ext) if !ext.is_empty() => tr!("{0} file", ext.to_uppercase()),
        _ => tr!("File").into(),
    }
}

/// Dot-files are hidden on Linux and macOS.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

/// `(hidden, system)` out of an entry's raw Windows file attributes.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn attr_flags(bits: u32) -> Attributes {
    (bits & ATTRIBUTE_HIDDEN != 0, bits & ATTRIBUTE_SYSTEM != 0)
}

/// The attributes of the entry whose metadata this is: a link's own, never its
/// target's. Files record none off Windows.
pub fn own_attributes(meta: Option<&std::fs::Metadata>) -> Attributes {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        attr_flags(meta.map_or(0, |m| m.file_attributes()))
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        (false, false)
    }
}

/// A folder's entry attributes. Off Windows none are read, so a listing costs
/// what it always did there.
pub fn entry_attributes(item: &std::fs::DirEntry) -> Attributes {
    #[cfg(windows)]
    {
        item.metadata().ok().map_or((false, false), |m| own_attributes(Some(&m)))
    }
    #[cfg(not(windows))]
    {
        let _ = item;
        (false, false)
    }
}

/// Whether an entry is hidden: a dot name (every platform) or the Windows
/// hidden attribute.
pub fn is_hidden(name: &str, attributes: Attributes) -> bool {
    is_hidden_name(name) || attributes.0
}

/// A hidden entry that is a system one too: Explorer's "protected" entry.
#[cfg_attr(not(test), allow(dead_code))]
pub fn is_protected(attributes: Attributes) -> bool {
    let (hidden, system) = attributes;
    hidden && system
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_bits_say_hidden_and_system() {
        assert_eq!(attr_flags(0), (false, false), "no attribute set");
        assert_eq!(attr_flags(ATTRIBUTE_HIDDEN), (true, false));
        assert_eq!(attr_flags(ATTRIBUTE_SYSTEM), (false, true));
        assert_eq!(attr_flags(ATTRIBUTE_HIDDEN | ATTRIBUTE_SYSTEM), (true, true));
        assert_eq!(attr_flags(0x20), (false, false), "an ordinary file is an archive, which says neither");
    }

    #[test]
    fn a_dot_name_is_hidden_and_so_is_a_hidden_or_protected_entry() {
        assert!(is_hidden(".config", (false, false)), "a dot name needs no attribute");
        assert!(!is_hidden("config", (false, false)));
        assert!(is_hidden("desktop.ini", (true, false)), "the hidden attribute");
        assert!(is_hidden("pagefile.sys", (true, true)), "protected");
        assert!(!is_hidden("notes.txt", (false, true)), "the system attribute alone is shown as usual");
        assert!(is_protected((true, true)));
        assert!(!is_protected((true, false)) && !is_protected((false, true)));
    }

    #[cfg(not(windows))]
    #[test]
    fn files_carry_no_attributes_off_windows() {
        let meta = std::fs::metadata(env!("CARGO_MANIFEST_DIR")).unwrap();
        assert_eq!(own_attributes(Some(&meta)), (false, false));
        assert_eq!(own_attributes(None), (false, false));
        let item = std::fs::read_dir(env!("CARGO_MANIFEST_DIR")).unwrap().next().unwrap().unwrap();
        assert_eq!(entry_attributes(&item), (false, false));
    }
}
