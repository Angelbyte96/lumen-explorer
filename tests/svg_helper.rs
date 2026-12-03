//! Lumen started as its own SVG helper (`--lumen-internal-draw-svg <path>
//! <side>`): whatever the file asks of resvg, only the helper pays for it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lumen-svg-helper-{}", std::process::id())).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn draw(path: &Path, side: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lumen")).arg("--lumen-internal-draw-svg").arg(path).arg(side).output().unwrap()
}

#[test]
fn the_helper_writes_the_drawing_with_its_size_first() {
    let dir = fixture("ok");
    let path = dir.join("wide.svg");
    std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"><rect width="200" height="200" fill="#0000ff"/></svg>"##).unwrap();
    let out = draw(&path, "256");
    assert!(out.status.success());
    let n = |at: usize| u32::from_le_bytes(out.stdout[at..at + 4].try_into().unwrap());
    assert_eq!([n(0), n(4), n(8), n(12)], [256, 128, 400, 200]);
    assert_eq!(out.stdout.len(), 16 + 256 * 128 * 4);
    assert_eq!(&out.stdout[16..20], &[0, 0, 255, 255], "the square, top left");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_the_helper_cannot_draw_ends_it_without_output() {
    let dir = fixture("bad");
    std::fs::write(dir.join("broken.svg"), "not an svg").unwrap();
    // A 1e7 px pattern tile asks resvg for terabytes: the allocation aborts
    // the helper (it is the app's process that must not die).
    std::fs::write(
        dir.join("tile.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="2048" height="2048"><pattern id="p" width="1e7" height="1e7" patternUnits="userSpaceOnUse"><rect width="1e7" height="1e7"/></pattern><rect width="2048" height="2048" fill="url(#p)"/></svg>"#,
    )
    .unwrap();
    for name in ["broken.svg", "tile.svg", "missing.svg"] {
        let started = Instant::now();
        let out = draw(&dir.join(name), "256");
        assert!(!out.status.success() && out.stdout.is_empty(), "{name}");
        assert!(started.elapsed() < Duration::from_secs(5), "{name}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nested_markers_end_the_helper_at_its_memory_cap() {
    let dir = fixture("markers");
    let points = "M0 0 L1 1 L2 2 L3 3 L4 4 L5 5 L6 6 L7 7 L8 8 L9 9 L10 10";
    let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" width="2048" height="2048">"#);
    for i in 1..12 {
        svg += &format!(r#"<marker id="k{i}" markerWidth="20" markerHeight="20" markerUnits="userSpaceOnUse"><path d="{points}" stroke="black" marker-mid="url(#k{})"/></marker>"#, i - 1);
    }
    svg += &format!(r#"<path d="{points}" stroke="black" marker-mid="url(#k11)"/></svg>"#);
    std::fs::write(dir.join("markers.svg"), svg).unwrap();
    let started = Instant::now();
    let out = draw(&dir.join("markers.svg"), "256");
    assert!(!out.status.success() && out.stdout.is_empty());
    // About 2 s in a release build, 8 in a debug one; without the cap it
    // runs on and takes gigabytes.
    assert!(started.elapsed() < Duration::from_secs(60), "{:?}", started.elapsed());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn odd_names_are_drawn_and_what_is_not_a_file_is_not_read() {
    let dir = fixture("names");
    let square = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
    std::fs::write(dir.join("-x.svg"), square).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lumen")).current_dir(&dir).args(["--lumen-internal-draw-svg", "-x.svg", "64"]).output().unwrap();
    assert!(out.status.success() && out.stdout.len() == 16 + 10 * 10 * 4, "a name starting with -");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = dir.join(std::ffi::OsStr::from_bytes(b"\xff.svg"));
        std::fs::write(&name, square).unwrap();
        assert!(draw(&name, "64").status.success(), "a name that is not UTF-8");
        assert!(draw(Path::new("/dev/zero"), "64").stdout.is_empty());
    }
    let out = draw(&dir, "64");
    assert_eq!((out.status.code(), out.stdout.len()), (Some(1), 0), "a folder");
    std::fs::remove_dir_all(dir).unwrap();
}
