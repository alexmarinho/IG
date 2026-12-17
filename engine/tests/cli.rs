//! The `ig` binary, run as a user would run it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn ig(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ig")).args(args).current_dir(repo()).output().expect("run ig")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A scratch file unique to this test.
fn scratch(name: &str, contents: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ig-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let path = dir.join(name);
    std::fs::write(&path, contents).expect("write scratch file");
    path
}

fn as_arg(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

#[test]
fn solve_reaches_the_best_known_cost() {
    let out = ig(&["solve", "masclib/NCOS_01.csv", "--seconds", "5", "--target", "800"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(stdout.starts_with("NCOS_01: n=8 best=800 "), "{stdout}");
    assert!(stdout.contains("Mevals/s"), "{stdout}");
}

#[test]
fn a_missing_or_malformed_instance_is_an_error_not_a_panic() {
    let out = ig(&["solve", "masclib/NO_SUCH_INSTANCE.csv"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).starts_with("error: masclib/NO_SUCH_INSTANCE.csv"), "{}", text(&out.stderr));

    let bad = scratch("bad.csv", "ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE\nACTIVITY,zero,0\n");
    let out = ig(&["solve", as_arg(&bad)]);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("line 2"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn command_line_mistakes_print_the_usage() {
    for args in [
        &["solve", "masclib/NCOS_01.csv", "--secs", "1"][..],
        &["solve", "masclib/NCOS_01.csv", "--seconds"],
        &["solve"],
        &["validate", "masclib"],
        &["frobnicate"],
        &[],
    ] {
        let out = ig(args);
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.starts_with("error: ") && stderr.contains("usage:"), "{args:?}: {stderr}");
    }
}

#[test]
fn validate_compares_with_the_benchmark() {
    let bench = scratch("bench.json", r#"{"NCOS_01": [8, 800, "0"], "NCOS_01a": [8, 800, "0"]}"#);
    let out = ig(&["validate", "masclib", as_arg(&bench), "--seconds", "5"]);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(stdout.contains("NCOS_01            8      800.0        800     0.00 ✓"), "{stdout}");
    assert!(stdout.contains("matched-or-beat best-known: 2/2 (improved: 0)"), "{stdout}");

    let missing = scratch("missing.json", r#"{"NO_SUCH_INSTANCE": [8, 800]}"#);
    let out = ig(&["validate", "masclib", as_arg(&missing)]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("NO_SUCH_INSTANCE.csv"), "{}", text(&out.stderr));
}
