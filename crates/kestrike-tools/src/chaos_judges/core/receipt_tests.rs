#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::super::evidence_support::{Run, object, scenario};
use super::super::{BROKEN, INVALID};
use super::{Judged, KEY, Start, receipt_directory, receipt_for, stamp_at};
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;

#[test]
fn a_time_is_written_with_every_field_padded_on_the_gregorian_calendar() {
    let times = [
        (0, "1970-01-01T00:00:00Z"),
        (59, "1970-01-01T00:00:59Z"),
        (951_782_399, "2000-02-28T23:59:59Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (1_709_251_199, "2024-02-29T23:59:59Z"),
        (1_709_251_200, "2024-03-01T00:00:00Z"),
        (1_795_215_480, "2026-11-20T22:58:00Z"),
        (4_107_542_400, "2100-03-01T00:00:00Z"),
        (253_402_300_799, "9999-12-31T23:59:59Z"),
    ];
    for (seconds, written) in times {
        assert_eq!(stamp_at(seconds), written);
        assert!(super::super::stamp(&Value::String(Text::from(written))));
    }
}

fn start(top: &Path) -> Start<'_> {
    Start {
        top,
        tool: "the-judge",
    }
}

fn library() -> &'static str {
    crate::judges::digest("chaos_judges").expect("the build hashes the judges")
}

#[test]
fn a_receipt_names_the_row_the_command_the_digests_read_and_the_verdict() {
    let run = Run::new("r-one");
    run.write("extra.json", b"{}");
    let evidence = run.opened(&run.record());
    let (row, scenario) = (object(r#"{"id": "i-one", "status": "x"}"#), scenario());
    let (row_id, detail) = (Text::from("i-one"), Text::from("the detail \u{e9}"));
    let judged = Judged {
        row_id: &row_id,
        row: Some(&row),
        scenario: Some(&scenario),
        evidence: Some(&evidence),
        code: BROKEN,
        detail: &detail,
    };
    let receipt = receipt_for(&start(Path::new("/top")), &judged, "2026-11-20T23:00:00Z");
    let digest = |row| Value::String(Text::from(super::row_digest(row)));
    let key = object(&format!(
        r#"{{"row": "i-one", "scenario": "s-one", "mode": "live", "defect": "",
            "command": ["the-judge", "i-one"],
            "evidence": {{"run.json": "{}"}},
            "system_build": "{}", "harness": {{"harness": "h"}}, "judge": {{"the-judge": "{}"}},
            "rows": {{"i-one": {}, "s-one": {}}}, "outcome": "broken", "detail": "the detail \u00e9"}}"#,
        crate::python::hexdigest(&fs::read(run.directory().join("run.json")).expect("the record")),
        "a".repeat(64),
        library(),
        crate::json::line(&digest(&row)),
        crate::json::line(&digest(&scenario)),
    ));
    assert_eq!(receipt.get("key"), Some(&Value::Object(key)));
    let written = match receipt.get("key") {
        Some(Value::Object(key)) => key.iter().map(|(name, _)| name.to_string()).collect(),
        _ => Vec::new(),
    };
    assert_eq!(written, KEY);
    let times = object(&format!(
        r#"{{"run_id": "r-one", "started": "2026-11-20T22:58:00Z", "judged": "2026-11-20T23:00:00Z",
            "interpreter": "the-judge {}"}}"#,
        env!("CARGO_PKG_VERSION")
    ));
    assert_eq!(receipt.get("run"), Some(&Value::Object(times)));
    assert_eq!(receipt.len(), 2);
}

#[test]
fn a_receipt_without_evidence_holds_the_row_s_id_and_no_run() {
    let (row_id, detail) = (Text::from("i-one"), Text::from("d"));
    let judged = Judged {
        row_id: &row_id,
        row: None,
        scenario: None,
        evidence: None,
        code: INVALID,
        detail: &detail,
    };
    let receipt = receipt_for(&start(Path::new("/top")), &judged, "2026-11-20T23:00:00Z");
    let key = object(&format!(
        r#"{{"row": "i-one", "scenario": null, "mode": null, "defect": null, "command": ["the-judge", "i-one"],
            "evidence": {{}}, "system_build": null, "harness": null, "judge": {{"the-judge": "{}"}}, "rows": {{}},
            "outcome": "invalid", "detail": "d"}}"#,
        library()
    ));
    assert_eq!(receipt.get("key"), Some(&Value::Object(key)));
}

fn tree() -> (Scratch, PathBuf) {
    let scratch = Scratch::new("chaos-judges-receipt");
    let top = scratch.0.join("top");
    fs::create_dir_all(top.join("chaos/receipts/r-one/deep")).expect("the receipts tree");
    (scratch, top)
}

fn refused(top: &Path, path: &Path) -> (String, String) {
    let text = Text::from_os(path.as_os_str());
    let refused = receipt_directory(top, &text).expect_err("the path is refused");
    (refused.class.to_owned(), refused.words.to_string())
}

#[test]
fn a_receipt_goes_into_a_directory_below_the_tree_s_receipts() {
    let (_scratch, top) = tree();
    let base = top.join("chaos/receipts");
    let here = std::env::current_dir().expect("a working directory");
    let mut relative: PathBuf = here.components().skip(1).map(|_| "..").collect();
    relative.push(base.strip_prefix("/").expect("an absolute path"));
    assert!(relative.is_relative());
    for (path, name) in [
        (base.join("r-one/i.json"), "i.json"),
        (base.join("r-one/deep/../deep/j.json"), "j.json"),
        (relative.join("r-one/k.json"), "k.json"),
    ] {
        let text = Text::from_os(path.as_os_str());
        let (folder, file) = receipt_directory(&top, &text).expect("a directory under receipts");
        assert_eq!(file, name);
        let held = fs::read_link(format!(
            "/proc/self/fd/{}",
            std::os::fd::AsRawFd::as_raw_fd(&folder)
        ));
        assert_eq!(
            held.expect("the held directory"),
            path.parent()
                .expect("a parent")
                .canonicalize()
                .expect("resolves")
        );
    }
    let outside = |path: &Path| {
        let shown = Text::from_os(path.as_os_str()).repr();
        (
            "ValueError".to_owned(),
            format!("the receipt {shown} lies outside a directory under chaos/receipts/"),
        )
    };
    for path in [
        base.join("i.json"),
        top.join("chaos/i.json"),
        top.join("chaos/runs/r-one/i.json"),
        base.join("r-one/.."),
    ] {
        assert_eq!(refused(&top, &path), outside(&path), "{}", path.display());
    }
    let (class, _) = refused(&top, &base.join("absent/i.json"));
    assert_eq!(class, "FileNotFoundError");
}

#[test]
fn a_receipt_path_through_a_link_is_refused() {
    let (scratch, top) = tree();
    let base = top.join("chaos/receipts");
    symlink(base.join("r-one"), base.join("linked")).expect("a link");
    symlink(&top, scratch.0.join("other")).expect("a link");
    let linked = |path: &Path| {
        let shown = Text::from_os(path.as_os_str()).repr();
        (
            "ValueError".to_owned(),
            format!("the receipt {shown} names a path through a link"),
        )
    };
    for path in [
        base.join("linked/i.json"),
        scratch.0.join("other/chaos/receipts/r-one/i.json"),
        PathBuf::from("/"),
    ] {
        assert_eq!(refused(&top, &path), linked(&path), "{}", path.display());
    }
    fs::rename(&base, top.join("chaos/real")).expect("the receipts move");
    symlink("real", &base).expect("a link");
    let path = top.join("chaos/real/r-one/i.json");
    assert_eq!(refused(&top, &path), linked(&path));
}

#[test]
fn each_component_below_the_receipts_opens_as_a_directory_through_no_link() {
    let (_scratch, top) = tree();
    let base = top.join("chaos/receipts");
    let held = super::descended(&base, Path::new("r-one/deep")).expect("a chain of directories");
    let entry = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&held));
    let reached = fs::read_link(entry).expect("the held directory");
    assert_eq!(
        reached,
        base.join("r-one/deep").canonicalize().expect("resolves")
    );
    symlink("deep", base.join("r-one/linked")).expect("a link to a directory");
    fs::create_dir(base.join("r-one/deep/inner")).expect("a directory behind the link");
    fs::write(base.join("r-one/file"), b"").expect("a regular file");
    symlink(base.join("r-one"), top.join("chaos/aside")).expect("a link to a directory");
    for (from, below) in [
        (&base, "r-one/linked"),
        (&base, "r-one/linked/inner"),
        (&base, "r-one/file"),
        (&top.join("chaos/aside"), "deep"),
    ] {
        let refused = super::descended(from, Path::new(below)).expect_err(below);
        let words = refused.words.to_string();
        assert_eq!(refused.class, "NotADirectoryError", "{below}: {words}");
        assert!(
            words.starts_with("[Errno 20] Not a directory: '"),
            "{below}: {words}"
        );
    }
}
