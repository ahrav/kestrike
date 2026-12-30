use std::fs;
use std::path::Path;

/// The path, below the checkout's top, that `path`, the text of a `#[path]` attribute of the
/// source `includer`, names, or `None` for a rooted path and for one that climbs above the
/// checkout's top. The check reads the path's text and follows no link: an empty part and a
/// `.` name no directory and are passed over, so each `..` leaves a directory of the includer's
/// own path.
fn resolved(includer: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = includer.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

/// The path, below the checkout's top, of the file that the source `includer` takes as its
/// module `answer` through a `#[path]` attribute. A path that [`resolved`] refuses names no
/// file of the checkout by its text and fails the case.
fn included(top: &Path, includer: &str) -> String {
    let text = fs::read_to_string(top.join(includer)).unwrap();
    let (ahead, _) = text.split_once("\"]\nmod answer;").expect(includer);
    let (_, path) = ahead.rsplit_once("#[path = \"").expect(includer);
    resolved(includer, path).unwrap_or_else(|| panic!("{includer}: {path} leaves the checkout"))
}

/// [`resolved`] holds a path to the checkout by its text. The two attributes of the tree, and a
/// spelling of one with a `.` and a repeated separator, name the reader. A path with a `.` or
/// an empty part ahead of its parent steps, which a compiler resolves one directory above the
/// checkout, and a rooted path are refused: a resolver that kept each part as a directory took
/// a parent step off such a part and rebuilt the reader's path from the rest.
#[test]
fn a_path_that_leaves_the_checkout_behind_a_dot_or_an_empty_part_is_refused() {
    const READER: &str = "crates/kestrike-tools/src/tools/native_install/reader.rs";
    const BUILD: &str = "crates/spdk-sys/build.rs";
    for (includer, path) in [
        (
            BUILD,
            "../kestrike-tools/src/tools/native_install/reader.rs",
        ),
        (
            "crates/spdk-sys/src/lib.rs",
            "../../kestrike-tools/src/tools/native_install/reader.rs",
        ),
        (
            BUILD,
            "./..//kestrike-tools/./src/tools/native_install/reader.rs",
        ),
    ] {
        assert_eq!(
            resolved(includer, path).as_deref(),
            Some(READER),
            "{includer}: {path}"
        );
    }
    for path in [
        "./../../../crates/kestrike-tools/src/tools/native_install/reader.rs",
        "..//../../crates/kestrike-tools/src/tools/native_install/reader.rs",
        "/../../../crates/kestrike-tools/src/tools/native_install/reader.rs",
        "/crates/kestrike-tools/src/tools/native_install/reader.rs",
    ] {
        assert_eq!(resolved(BUILD, path), None, "{path}");
    }
}

/// The build script and the library of `spdk-sys` include the reader of `pkg-config`'s answers
/// by its path, and that file is the module `reader` of this tool, a source of this crate. It
/// stands under a directory that the build lists among the tools' inputs, so a change of the
/// reader alone selects the hook's rows that a change of the tools' sources selects. A reader
/// under `crates/spdk-sys` stands under no entry of that list.
#[test]
fn the_reader_that_spdk_sys_includes_is_a_build_input_of_the_tools() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for includer in ["crates/spdk-sys/build.rs", "crates/spdk-sys/src/lib.rs"] {
        let reader = included(&top, includer);
        assert_eq!(
            reader, "crates/kestrike-tools/src/tools/native_install/reader.rs",
            "{includer}"
        );
        let listed = |input: &&str| input.ends_with('/') && reader.starts_with(*input);
        assert!(
            crate::judges::TOOL_BUILD_INPUTS.iter().any(listed),
            "{includer}: {reader}"
        );
    }
}
