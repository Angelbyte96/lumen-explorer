//! SVG files drawn by resvg, for the Icons cards and the preview panel, and
//! the nesting check that keeps an untrusted SVG from recursing too deep
//! (shared with the icon theme's icons on Linux).
//!
//! A few bytes of SVG can ask resvg for minutes of work, gigabytes, or an
//! allocation so big the process aborts (a huge pattern tile, nested
//! markers), and its drawing cannot be stopped midway. So a user's file is
//! drawn by Lumen started again as a helper (`HELPER_FLAG`), capped in
//! memory and stopped after `TIMEOUT`: whatever the file does, only the
//! helper dies, and the file is left to its type icon.

use std::io::Write;
use std::path::Path;

use super::preview::Picture;

/// The argument that starts Lumen as the SVG helper: `HELPER_FLAG <path> <side>`.
pub const HELPER_FLAG: &str = "--lumen-internal-draw-svg";

/// A drawing that takes longer is stopped.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What the helper may hold, in bytes of address space on Unix (stacks and
/// allocator arenas included) and of committed memory on Windows.
const MEMORY_LIMIT: u64 = 512 << 20;

/// Icons nest a handful of groups; past this an SVG is not drawn, as
/// resvg would recurse that deep (a file is not ours to trust).
pub const MAX_NESTING: usize = 256;

/// The stack of a thread that draws SVGs: resvg walks an SVG's nesting
/// recursively. Reserved address space, not memory in use.
pub const STACK: usize = 32 << 20;

pub fn is_svg(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// The SVG file at `path` drawn as `draw` does, by the helper; `None` when
/// it cannot be drawn, or the helper fails, runs out of memory or of time.
pub fn picture(path: &Path, side: u32) -> Option<Picture> {
    // The running binary even if it was replaced or deleted since.
    #[cfg(target_os = "linux")]
    let exe = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let exe = std::env::current_exe().ok()?;
    let mut command = std::process::Command::new(exe);
    command.arg(HELPER_FLAG).arg(path).arg(side.to_string());
    picture_from(command, side, TIMEOUT)
}

fn picture_from(command: std::process::Command, side: u32, timeout: std::time::Duration) -> Option<Picture> {
    decode(&super::preview::run_for(command, timeout).ok()?, side)
}

/// The helper's whole run: draws the file named in `args` (after the flag)
/// and writes it to stdout as `encode` does; the exit code.
pub fn helper(args: &[std::ffi::OsString]) -> i32 {
    let [path, side] = args else { return 2 };
    let Some(side) = side.to_str().and_then(|s| s.parse::<u32>().ok()).filter(|&s| (1..=8192).contains(&s)) else { return 2 };
    if !cap_memory(MEMORY_LIMIT) {
        return 3;
    }
    let path = std::path::PathBuf::from(path);
    // resvg recurses per nesting level: a stack as deep as the app's threads'.
    let drawn = std::thread::Builder::new().stack_size(STACK).spawn(move || {
        let bytes = std::fs::metadata(&path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= super::preview::IMAGE_LIMIT)
            .and_then(|_| std::fs::read(&path).ok())?;
        draw(&bytes, side)
    });
    let Some(picture) = drawn.ok().and_then(|thread| thread.join().ok()).flatten() else { return 1 };
    let mut out = std::io::stdout().lock();
    if out.write_all(&encode(&picture)).and_then(|_| out.flush()).is_err() {
        return 1;
    }
    0
}

/// Limits this process's memory to `bytes`; whether it could. A helper
/// that runs out aborts: with no core dump, so the system's crash reporter
/// (apport, systemd-coredump) is not started for every hostile file.
#[cfg(unix)]
fn cap_memory(bytes: u64) -> bool {
    let limit = libc::rlimit { rlim_cur: bytes as libc::rlim_t, rlim_max: bytes as libc::rlim_t };
    let no_core = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: plain calls with valid structs; they only lower this process's limits.
    unsafe {
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        libc::setrlimit(libc::RLIMIT_CORE, &no_core) == 0 && libc::setrlimit(libc::RLIMIT_AS, &limit) == 0
    }
}

/// Limits this process's memory to `bytes` through a job of its own (which
/// also ends with it); whether it could.
#[cfg(windows)]
fn cap_memory(bytes: u64) -> bool {
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    info.ProcessMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
    // SAFETY: the job handle is ours and stays open for the process's life
    // (the limit lasts as long as the job); `info` outlives the call.
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else { return false };
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32).is_ok()
            && AssignProcessToJobObject(job, GetCurrentProcess()).is_ok()
    }
}

/// A picture as the helper writes it: four little-endian `u32` (width,
/// height, original width, original height), then the RGBA pixels.
fn encode(picture: &Picture) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + picture.rgba.len());
    for n in [picture.size[0] as u32, picture.size[1] as u32, picture.original[0], picture.original[1]] {
        out.extend(n.to_le_bytes());
    }
    out.extend(&picture.rgba);
    out
}

/// What `encode` wrote, if it is whole and fits `side`.
fn decode(bytes: &[u8], side: u32) -> Option<Picture> {
    let (header, rgba) = bytes.split_at_checked(16)?;
    let n = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let (width, height) = (n(0), n(4));
    if !(1..=side).contains(&width) || !(1..=side).contains(&height) || rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return None;
    }
    Some(Picture { size: [width as usize, height as usize], original: [n(8), n(12)], rgba: rgba.to_vec() })
}

/// The SVG in `bytes` at its own size, scaled down so its longest side fits
/// `side` (never up, as other pictures); `None` when it nests too deep, uses
/// filters or cannot be read. Runs in the helper: see the module's notes. Linked or embedded images are not loaded: no
/// file but this one is read, and no nested SVG escapes the nesting check.
/// A few bytes of filters (a wide blur or morphology) take resvg minutes and
/// gigabytes, and its drawing cannot be stopped midway, so a file with any
/// is left to its type icon.
pub fn draw(bytes: &[u8], side: u32) -> Option<Picture> {
    use resvg::{tiny_skia, usvg};
    if nesting(bytes) > MAX_NESTING {
        return None;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).ok().filter(|tree| tree.filters().is_empty())?;
    let size = tree.size();
    let scale = (side as f32 / size.width().max(size.height())).min(1.0);
    let fit = |length: f32| ((length * scale).round() as u32).clamp(1, side);
    let (width, height) = (fit(size.width()), fit(size.height()));
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia's pixels are premultiplied; textures take them straight.
    let rgba = pixmap.pixels().iter().flat_map(|px| {
        let px = px.demultiply();
        [px.red(), px.green(), px.blue(), px.alpha()]
    });
    Some(Picture {
        size: [width as usize, height as usize],
        original: [size.width().round().max(1.0) as u32, size.height().round().max(1.0) as u32],
        rgba: rgba.collect(),
    })
}

/// How deep the SVG's elements nest, read from its tags without parsing
/// (resvg's XML parser itself recurses per level). Quoted attribute
/// values, comments, CDATA and processing instructions are skipped
/// whole; a DOCTYPE with an internal subset (entities, which could nest
/// unseen) or a file whose tags do not close is past any limit.
pub fn nesting(bytes: &[u8]) -> usize {
    const PAST: usize = usize::MAX;
    let find = |from: usize, what: &[u8]| bytes.get(from..)?.windows(what.len()).position(|w| w == what).map(|at| from + at);
    // The `>` ending a tag that starts at `from`, quotes skipped; whether
    // an unquoted `[` came first.
    let tag_end = |from: usize| -> Option<(usize, bool)> {
        let (mut quote, mut bracket) = (None, false);
        for (at, &b) in bytes.iter().enumerate().skip(from) {
            match (quote, b) {
                (Some(q), _) if b == q => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'[') => bracket = true,
                (None, b'>') => return Some((at, bracket)),
                _ => {}
            }
        }
        None
    };
    let (mut depth, mut deepest, mut at) = (0usize, 0usize, 0usize);
    while let Some(lt) = find(at, b"<") {
        let rest = &bytes[lt + 1..];
        let end = if rest.starts_with(b"!--") {
            find(lt + 4, b"-->").map(|e| e + 3)
        } else if rest.starts_with(b"![CDATA[") {
            find(lt + 9, b"]]>").map(|e| e + 3)
        } else if rest.starts_with(b"?") {
            find(lt + 2, b"?>").map(|e| e + 2)
        } else {
            let Some((gt, bracket)) = tag_end(lt + 1) else { return PAST };
            match rest.first() {
                Some(b'!') if bracket => return PAST,
                Some(b'!') => {}
                Some(b'/') => match depth.checked_sub(1) {
                    Some(up) => depth = up,
                    None => return PAST,
                },
                _ if bytes[..gt].trim_ascii_end().ends_with(b"/") => {}
                _ => {
                    depth += 1;
                    deepest = deepest.max(depth);
                }
            }
            Some(gt + 1)
        };
        let Some(end) = end else { return PAST };
        at = end;
    }
    if depth == 0 { deepest } else { PAST }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"><rect x="0" y="0" width="200" height="200" fill="#0000ff"/></svg>"##;

    #[test]
    fn an_svg_is_drawn_at_its_size_scaled_down_to_fit_with_straight_colours() {
        let big = draw(SQUARE.as_bytes(), 100).expect("drawn");
        assert_eq!((big.size, big.original), ([100, 50], [400, 200]));
        let at = |p: &Picture, x: usize, y: usize| p.rgba[(y * p.size[0] + x) * 4..][..4].to_vec();
        assert_eq!(at(&big, 10, 10), [0, 0, 255, 255], "the square, left");
        assert_eq!(at(&big, 90, 10)[3], 0, "nothing on the right");
        let small = draw(SQUARE.as_bytes(), 1000).expect("drawn");
        assert_eq!(small.size, [400, 200], "never scaled up");
        let half = draw(br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="#ff0000" fill-opacity="0.5"/></svg>"##, 4).unwrap();
        let px = at(&half, 1, 1);
        assert!(px[0] >= 250 && px[3] > 100 && px[3] < 150, "not premultiplied: {px:?}");
    }

    #[test]
    fn broken_or_too_deep_svgs_are_not_drawn() {
        assert!(draw(b"not an svg", 64).is_none());
        let deep = format!("<svg>{}<rect/>{}</svg>", "<g>".repeat(100_000), "</g>".repeat(100_000));
        assert!(draw(deep.as_bytes(), 64).is_none());
    }

    #[test]
    fn linked_and_embedded_svgs_are_not_loaded() {
        let dir = crate::fs::ops::tests::fresh_fixture("svg-links");
        std::fs::write(dir.join("inner.svg"), SQUARE).unwrap();
        let href = dir.join("inner.svg");
        let linked = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="40" height="20"><image width="40" height="20" xlink:href="{}"/></svg>"#,
            href.display()
        );
        let picture_of = |svg: &str| draw(svg.as_bytes(), 64).expect("drawn");
        assert!(picture_of(&linked).rgba.chunks(4).all(|px| px[3] == 0), "a linked file is not read");
        use std::fmt::Write;
        let mut data = String::new();
        for b in SQUARE.bytes() {
            write!(data, "%{b:02X}").unwrap();
        }
        let embedded = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><image width="40" height="20" href="data:image/svg+xml,{data}"/></svg>"#);
        assert!(picture_of(&embedded).rgba.chunks(4).all(|px| px[3] == 0), "an embedded svg is not drawn");
    }

    #[test]
    fn svgs_with_filters_are_not_drawn_so_none_can_stall_a_thread() {
        let morph = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1000"><filter id="f"><feMorphology radius="500"/></filter><rect width="1000" height="1000" filter="url(#f)"/></svg>"#;
        let started = std::time::Instant::now();
        assert!(draw(morph, 256).is_none());
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        let shadow = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><filter id="s"><feDropShadow/></filter><g filter="url(#s)"><rect width="5" height="5"/></g></svg>"#;
        assert!(draw(shadow, 64).is_none(), "inside a group too");
    }

    #[test]
    fn degenerate_sizes_do_not_panic() {
        let ns = r#"xmlns="http://www.w3.org/2000/svg""#;
        for (attrs, drawn) in [
            (r#"width="0" height="0""#, false),
            (r#"width="-5" height="10""#, false),
            (r#"width="1e9" height="1e9""#, true),
            (r#"width="1e38" height="1""#, true),
            (r#"viewBox="0 0 300 100""#, true),
        ] {
            let picture = draw(format!(r#"<svg {ns} {attrs}><rect width="100%" height="100%"/></svg>"#).as_bytes(), 64);
            assert_eq!(picture.is_some(), drawn, "{attrs}");
            if let Some(picture) = picture {
                assert!(picture.size.iter().all(|&length| (1..=64).contains(&length)), "{attrs}: {:?}", picture.size);
            }
        }
    }

    #[test]
    fn entity_doctypes_and_external_uses_are_safe() {
        assert!(draw(br#"<!DOCTYPE svg [<!ENTITY a "x">]><svg xmlns="http://www.w3.org/2000/svg">&a;</svg>"#, 64).is_none());
        let used = draw(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><use href="/etc/passwd#x"/></svg>"#, 64).expect("drawn");
        assert!(used.rgba.chunks(4).all(|px| px[3] == 0));
    }

    #[test]
    fn what_the_helper_writes_is_read_back_only_when_whole_and_within_the_side() {
        let picture = draw(SQUARE.as_bytes(), 100).unwrap();
        let bytes = encode(&picture);
        let back = decode(&bytes, 100).expect("whole");
        assert_eq!((back.size, back.original, back.rgba == picture.rgba), ([100, 50], [400, 200], true));
        assert!(decode(&bytes, 99).is_none(), "wider than asked");
        assert!(decode(&bytes[..bytes.len() - 1], 100).is_none(), "cut short");
        assert!(decode(&[bytes.as_slice(), &[0]].concat(), 100).is_none(), "longer");
        assert!(decode(&bytes[..15], 100).is_none() && decode(&[], 100).is_none());
        assert!(decode(&[0; 16], 100).is_none(), "no pixels");
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_fails_or_runs_too_long_gives_no_picture() {
        use std::process::Command;
        let dir = crate::fs::ops::tests::fresh_fixture("svg-helper-fake");
        std::fs::write(dir.join("out"), encode(&draw(SQUARE.as_bytes(), 100).unwrap())).unwrap();
        let sh = |script: &str| {
            let mut command = Command::new("sh");
            command.arg("-c").arg(script).arg("sh").arg(dir.join("out"));
            command
        };
        let second = std::time::Duration::from_secs(1);
        assert_eq!(picture_from(sh(r#"cat "$1""#), 100, second).map(|p| p.size), Some([100, 50]));
        assert!(picture_from(sh(r#"cat "$1"; exit 1"#), 100, second).is_none(), "failed");
        assert!(picture_from(sh("kill -ABRT $$"), 100, second).is_none(), "aborted");
        let started = std::time::Instant::now();
        assert!(picture_from(sh(r#"cat "$1"; exec sleep 5"#), 100, second).is_none(), "too long");
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn the_helper_refuses_bad_arguments() {
        let os = |args: &[&str]| args.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        assert_eq!(helper(&os(&[])), 2);
        assert_eq!(helper(&os(&["a.svg"])), 2);
        assert_eq!(helper(&os(&["a.svg", "0"])), 2);
        assert_eq!(helper(&os(&["a.svg", "big"])), 2);
        assert_eq!(helper(&os(&["a.svg", "64", "extra"])), 2);
    }

    #[test]
    fn svgs_are_told_by_their_extension_in_any_case() {
        assert!(is_svg(Path::new("a.svg")) && is_svg(Path::new("b.SVG")));
        assert!(!is_svg(Path::new("c.svgz")) && !is_svg(Path::new("svg")));
    }
}
