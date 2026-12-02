use std::cell::Cell;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{Steps, below, components, resolved, walked};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

/// `text` reads `written` as the body of a JSON string, so `\udcc3\udca9` gives the two surrogates
/// that stand for the bytes of `é`, and writes `dir` for each `<dir>`.
fn text(written: &str, dir: &Path) -> Text {
    match json::parse_unique(&format!("\"{written}\"")).expect("the text is a JSON string") {
        Value::String(text) => text.replace(&Text::from("<dir>"), &Text::from_os(dir.as_os_str())),
        other => panic!("a text, not {other:?}"),
    }
}

/// `tree` makes `<dir>/tree` with the folder `é`, the folder named by the byte 0x80 before `dir`,
/// and seven links, among them `abs` to `<dir>/tree/é/a.rs`, `raw` to the folder whose name is no
/// UTF-8, and `loop` to itself.
fn tree(dir: &Path) -> PathBuf {
    let root = dir.join("tree");
    let raw = root.join(OsStr::from_bytes(b"\x80dir"));
    fs::create_dir_all(root.join("é/sub")).expect("the folders are made");
    fs::create_dir(&raw).expect("the folder is made");
    for file in [
        root.join("é/a.rs"),
        root.join("é/sub/b.rs"),
        raw.join("c.rs"),
    ] {
        fs::write(file, "x").expect("the file is written");
    }
    let absolute = root.join("é/a.rs");
    for (link, target) in [
        ("l", OsStr::new("é/a.rs")),
        ("é/in", OsStr::new("sub")),
        ("lé", OsStr::new("é")),
        ("raw", OsStr::from_bytes(b"\x80dir")),
        ("abs", absolute.as_os_str()),
        ("loop", OsStr::new("loop")),
        ("é/back", OsStr::new("../é")),
    ] {
        symlink(target, root.join(link)).expect("the link is made");
    }
    root
}

#[test]
fn components_are_the_names_between_slashes_without_the_empty_ones_and_the_dot() {
    let dir = Path::new("/nowhere");
    let parts = |written: &str| components(&text(written, dir)).collect::<Vec<_>>();
    assert_eq!(
        parts(r"/a//./b/../\udcc3\udca9/c/"),
        ["a", "b", "..", r"\udcc3\udca9", "c"].map(|name| text(name, dir))
    );
    assert_eq!(parts(""), [] as [Text; 0]);
    assert_eq!(parts("//./"), [] as [Text; 0]);
    assert_eq!(parts(".."), [Text::from("..")]);
}

/// Each expected text is the target the measurement script's `repository_path` returned for the
/// same cited path on the same tree under Python 3.9.25.
#[test]
fn a_component_stays_as_spelled_and_a_link_gives_its_target_decoded() {
    let scratch = Scratch::new("spelled");
    let root = tree(&scratch.0);
    for (cited, expected) in [
        ("é/a.rs", "<dir>/tree/é/a.rs"),
        (r"\udcc3\udca9/a.rs", r"<dir>/tree/\udcc3\udca9/a.rs"),
        (r"é/../\udcc3\udca9/a.rs", r"<dir>/tree/\udcc3\udca9/a.rs"),
        (r"\udcc3\udca9/../é/a.rs", "<dir>/tree/é/a.rs"),
        ("l", "<dir>/tree/é/a.rs"),
        (r"l\udcc3\udca9/a.rs", "<dir>/tree/é/a.rs"),
        (r"\udcc3\udca9/in/b.rs", r"<dir>/tree/\udcc3\udca9/sub/b.rs"),
        (r"\udcc3\udca9/in/../a.rs", r"<dir>/tree/\udcc3\udca9/a.rs"),
        (
            r"\udcc3\udca9/in/../in/b.rs",
            r"<dir>/tree/\udcc3\udca9/sub/b.rs",
        ),
        (r"\udcc3\udca9/in/../../é/in/b.rs", "<dir>/tree/é/sub/b.rs"),
        (r"\udcc3\udca9/back/a.rs", "<dir>/tree/é/a.rs"),
        (r"\udcc3\udca9/back/../é/a.rs", "<dir>/tree/é/a.rs"),
        (
            r"\udcc3\udca9/back/../\udcc3\udca9/a.rs",
            r"<dir>/tree/\udcc3\udca9/a.rs",
        ),
        ("raw/c.rs", r"<dir>/tree/\udc80dir/c.rs"),
        (r"\udc80dir/c.rs", r"<dir>/tree/\udc80dir/c.rs"),
        ("abs", "<dir>/tree/é/a.rs"),
        ("./é//a.rs/", "<dir>/tree/é/a.rs"),
        (
            r"<dir>/tree/\udcc3\udca9/a.rs",
            r"<dir>/tree/\udcc3\udca9/a.rs",
        ),
        (r"\udcc3\udca9", r"<dir>/tree/\udcc3\udca9"),
    ] {
        let found = resolved(&root, &text(cited, &scratch.0));
        assert_eq!(
            found.map_err(|error| error.to_string()),
            Ok(text(expected, &scratch.0)),
            "{cited}"
        );
    }
}

#[test]
fn a_parent_step_drops_the_last_component_and_stays_at_the_root_of_the_file_system() {
    let scratch = Scratch::new("spelled-parent");
    let root = tree(&scratch.0);
    let found = |cited: &str| resolved(&root, &text(cited, &scratch.0)).expect("the path resolves");
    assert_eq!(found(r"\udcc3\udca9/.."), text("<dir>/tree", &scratch.0));
    assert_eq!(found(r"\udcc3\udca9/../.."), text("<dir>", &scratch.0));
    assert_eq!(found("/.."), Text::from("/"));
    assert_eq!(found("//"), Text::from("/"));
}

/// The measurement script answers each of these paths with `does not resolve`.
#[test]
fn a_component_that_cannot_be_read_ends_the_walk_with_its_error() {
    let scratch = Scratch::new("spelled-errors");
    let root = tree(&scratch.0);
    let error = |cited: &str| {
        resolved(&root, &text(cited, &scratch.0)).expect_err("the path does not resolve")
    };
    assert_eq!(
        error(r"\udcc3\udca9/missing.rs").kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        error(r"\udcc3\udca9/a.rs/x").raw_os_error(),
        Some(libc::ENOTDIR)
    );
    let shown = scratch.0.join("tree/loop").display().to_string();
    assert_eq!(
        error("loop").to_string(),
        format!("symlink loop from {shown}")
    );
    for unencoded in [r"\ud800/a.rs", r"é/\udc00"] {
        let error = error(unencoded);
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{unencoded}");
        assert_eq!(error.to_string(), "surrogates not allowed", "{unencoded}");
    }
    assert_eq!(
        error(r"\udcc3\udca9\u0000/a.rs").kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn a_link_met_again_is_tested_before_its_first_resolution_is_reused() {
    for change in ["none", "removed", "a directory"] {
        let scratch = Scratch::new("spelled-again");
        let alias = scratch.0.join("alias");
        fs::create_dir(scratch.0.join("real")).expect("the folder is made");
        fs::write(scratch.0.join("real/x"), "x").expect("the file is written");
        symlink("real", &alias).expect("the link is made");
        let (visits, reads) = (Cell::new(0), Cell::new(0));
        let status = |file: &Path| {
            if file == alias {
                visits.set(visits.get() + 1);
            }
            if file == alias && visits.get() == 2 && change != "none" {
                fs::remove_file(&alias).expect("the link is removed");
                if change == "a directory" {
                    fs::create_dir(&alias).expect("the folder is made");
                    fs::write(alias.join("x"), "x").expect("the file is written");
                }
            }
            fs::symlink_metadata(file)
        };
        let target = |file: &Path| {
            reads.set(reads.get() + 1);
            fs::read_link(file)
        };
        let steps = Steps {
            status: &status,
            target: &target,
        };
        let found = walked(&scratch.0, &Text::from("alias/../alias/x"), &steps);
        assert_eq!(
            visits.get(),
            2,
            "{change}: each visit of the link is tested"
        );
        assert_eq!(reads.get(), 1, "{change}: the link's target is read once");
        let found = found.map_err(|error| error.kind());
        let expected = match change {
            "none" => Ok(text("<dir>/real/x", &scratch.0)),
            "removed" => Err(io::ErrorKind::NotFound),
            _ => Ok(text("<dir>/alias/x", &scratch.0)),
        };
        assert_eq!(found, expected, "{change}");
    }
}

#[test]
fn a_path_is_joined_to_its_root_by_one_slash() {
    let path = Text::from("src/lib.rs");
    for (root, joined) in [
        ("/", "/src/lib.rs"),
        ("/repo", "/repo/src/lib.rs"),
        ("/repo/", "/repo/src/lib.rs"),
    ] {
        assert_eq!(below(Path::new(root), &path), Text::from(joined), "{root}");
    }
}

#[test]
fn a_relative_path_is_looked_up_from_the_working_directory_and_made_absolute_by_its_text() {
    let scratch = Scratch::new("spelled-relative");
    let root = tree(&scratch.0);
    let here = std::env::current_dir().expect("the working directory is read");
    let held = Text::from_os(here.as_os_str());
    assert_eq!(resolved(Path::new(""), &Text::from(".")).ok(), Some(held));
    let above = here.parent().unwrap_or(&here);
    assert_eq!(
        resolved(Path::new(""), &Text::from("..")).ok(),
        Some(Text::from_os(above.as_os_str()))
    );
    let climb = "../".repeat(here.components().count() + 1);
    let below = root.strip_prefix("/").expect("a scratch path is absolute");
    let below = below.to_str().expect("a scratch path is UTF-8");
    for (cited, expected) in [
        (r"\udcc3\udca9/a.rs", r"<dir>/tree/\udcc3\udca9/a.rs"),
        (r"\udcc3\udca9/in/../../l", "<dir>/tree/é/a.rs"),
        ("abs", "<dir>/tree/é/a.rs"),
    ] {
        let cited = text(&format!("{climb}{below}/{cited}"), &scratch.0);
        assert!(!cited.as_bytes().starts_with(b"/"), "{cited:?} is relative");
        let found = resolved(Path::new(""), &cited);
        assert_eq!(
            found.map_err(|error| error.to_string()),
            Ok(text(expected, &scratch.0)),
            "{cited:?}"
        );
    }
}

#[test]
fn a_missing_first_component_ends_the_walk_with_its_error_before_a_long_rest() {
    let scratch = Scratch::new("spelled-early");
    let cited = Text::from(format!("missing/{}", "a/".repeat(1 << 20)).as_str());
    let error = resolved(&scratch.0, &cited).expect_err("the path does not resolve");
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    let mut names = components(&cited);
    assert_eq!(names.next(), Some(Text::from("missing")));
    assert_eq!(names.next(), Some(Text::from("a")));
}
