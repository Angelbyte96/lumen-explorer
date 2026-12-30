//! `lumen --version`: the update button asks a downloaded Lumen this before
//! installing it, so every release has to answer the same way.

use std::process::Command;

#[test]
fn version_is_printed_alone_and_lumen_leaves() {
    let out = Command::new(env!("CARGO_BIN_EXE_lumen")).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), concat!("lumen ", env!("CARGO_PKG_VERSION"), "\n"));
    assert!(out.stderr.is_empty());
}
