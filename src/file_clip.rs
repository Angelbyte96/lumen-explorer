//! `x-special/gnome-copied-files`, the list of copied or cut files that
//! Nautilus and other Linux file managers put on the clipboard: `copy` or
//! `cut`, then one `file://` URI per line. Nautilus refuses an empty line, so
//! there is no newline at the end.

use crate::clipboard::Clip;
use crate::fs::transfer::Mode;
use crate::wayland_dnd::{parse_uri_list, uri_list};

pub(crate) const GNOME_FILES: &str = "x-special/gnome-copied-files";

pub(crate) fn encode(clip: &Clip) -> Vec<u8> {
    let mut out = match clip.mode {
        Mode::Copy => b"copy".to_vec(),
        Mode::Move => b"cut".to_vec(),
    };
    // The URIs have their newlines percent-encoded: every line break is uri_list's own.
    for uri in uri_list(&clip.paths).split(|&b| b == b'\n').map(<[u8]>::trim_ascii).filter(|uri| !uri.is_empty()) {
        out.push(b'\n');
        out.extend_from_slice(uri);
    }
    out
}

pub(crate) fn decode(data: &[u8]) -> Option<Clip> {
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |last| last + 1);
    let data = &data[..end];
    let mut lines = data.splitn(2, |&b| b == b'\n');
    let first = lines.next().unwrap_or_default().trim_ascii();
    let rest = lines.next().unwrap_or_default();
    let (mode, list) = match first {
        b"cut" => (Mode::Move, rest),
        b"copy" => (Mode::Copy, rest),
        // No marker: the first line may be a file.
        _ => (Mode::Copy, data),
    };
    let paths = parse_uri_list(list);
    (!paths.is_empty()).then_some(Clip { paths, mode })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;

    fn clip(paths: &[&str], mode: Mode) -> Clip {
        Clip { paths: paths.iter().map(PathBuf::from).collect(), mode }
    }

    #[test]
    fn the_marker_then_one_uri_per_line_with_no_newline_at_the_end() {
        assert_eq!(encode(&clip(&["/tmp/a b", "/tmp/c"], Mode::Copy)), b"copy\nfile:///tmp/a%20b\nfile:///tmp/c");
        assert_eq!(encode(&clip(&["/a"], Mode::Move)), b"cut\nfile:///a");
    }

    #[test]
    fn what_is_encoded_decodes_to_the_same_clip() {
        let mut cut = clip(&["/tmp/a b", "/tmp/line\nbreak", "/tmp/100%", "/tmp/ñ#?"], Mode::Move);
        cut.paths.push(PathBuf::from(OsString::from_vec(b"/tmp/a\xffb".to_vec())));
        assert_eq!(decode(&encode(&cut)), Some(cut));
    }

    #[test]
    fn the_first_line_says_cut_or_copy() {
        assert_eq!(decode(b"cut\nfile:///a"), Some(clip(&["/a"], Mode::Move)));
        assert_eq!(decode(b"copy\nfile:///a"), Some(clip(&["/a"], Mode::Copy)));
    }

    #[test]
    fn an_unknown_or_missing_marker_is_a_copy() {
        assert_eq!(decode(b"move\nfile:///a"), Some(clip(&["/a"], Mode::Copy)));
        assert_eq!(decode(b"file:///a\nfile:///b"), Some(clip(&["/a", "/b"], Mode::Copy)), "the first line is a file");
    }

    #[test]
    fn crlf_and_a_trailing_newline_or_nul_are_tolerated() {
        for data in [&b"cut\r\nfile:///a\r\nfile:///b\r\n"[..], b"cut\nfile:///a\nfile:///b\n", b"cut\nfile:///a\nfile:///b\0", b"cut\nfile:///a\nfile:///b\n\0"] {
            assert_eq!(decode(data), Some(clip(&["/a", "/b"], Mode::Move)), "{data:?}");
        }
    }

    #[test]
    fn only_files_of_this_machine_count_and_none_is_no_clip() {
        assert_eq!(decode(b"copy\nhttps://x/a\nfile://other/b\nfile:///c"), Some(clip(&["/c"], Mode::Copy)));
        for data in [&b""[..], b"cut", b"copy\n", b"cut\nhttps://x/a", b"\0"] {
            assert_eq!(decode(data), None, "{data:?}");
        }
    }
}
