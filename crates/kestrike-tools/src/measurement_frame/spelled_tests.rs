use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{names, resolved};
use crate::json::{self, Value};
use crate::paths::DEPTH;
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
fn names_are_the_components_between_slashes_without_the_empty_ones_and_the_dot() {
    let dir = Path::new("/nowhere");
    let parts = |written: &str| names(&text(written, dir));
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

/// The walk keeps its pending targets on the heap, so a chain of [`DEPTH`] links resolves on the
/// stack of the thread that runs this case.
#[test]
fn links_nested_to_the_depth_resolve_and_one_more_is_refused() {
    let scratch = Scratch::new("spelled-depth");
    let chain = |name: &str, links: usize| {
        for index in 0..links {
            let target = if index + 1 == links {
                "end".to_owned()
            } else {
                format!("{name}{}", index + 1)
            };
            symlink(target, scratch.0.join(format!("{name}{index}"))).expect("the link is made");
        }
        resolved(&scratch.0, &Text::from(format!("{name}0").as_str()))
    };
    fs::write(scratch.0.join("end"), "x").expect("the file is written");
    let deep = chain("deep", DEPTH).expect("the chain resolves");
    assert_eq!(deep, text("<dir>/end", &scratch.0));
    let past = chain("past", DEPTH + 1).expect_err("one link more is refused");
    let last = scratch.0.join(format!("past{DEPTH}")).display().to_string();
    assert_eq!(
        past.to_string(),
        format!("links nest more than {DEPTH} deep at {last}")
    );
}
