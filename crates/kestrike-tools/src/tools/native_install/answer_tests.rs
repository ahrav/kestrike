use std::fs;
use std::path::Path;

/// The path, below the checkout's top, of the file that the source `includer` takes as its
/// module `answer` through a `#[path]` attribute. A path that climbs above the checkout's top
/// names no file of the checkout and fails the case.
fn included(top: &Path, includer: &str) -> String {
    let text = fs::read_to_string(top.join(includer)).unwrap();
    let (ahead, _) = text.split_once("\"]\nmod answer;").expect(includer);
    let (_, path) = ahead.rsplit_once("#[path = \"").expect(includer);
    let mut parts: Vec<&str> = includer.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            ".." => assert!(
                parts.pop().is_some(),
                "{includer}: {path} leaves the checkout"
            ),
            name => parts.push(name),
        }
    }
    parts.join("/")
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
