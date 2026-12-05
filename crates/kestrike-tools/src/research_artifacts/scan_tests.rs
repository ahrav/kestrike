use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

use super::{admissions, manifests, on_stack, top};

#[test]
fn the_top_keeps_a_byte_that_is_no_utf8_and_loses_python_s_white_space() {
    assert_eq!(
        top(b"\x1c/x/w\xff \xe3\x80\x80\n").as_deref(),
        Some(OsStr::from_bytes(b"/x/w\xff"))
    );
    assert_eq!(top(b"../../\n").as_deref(), Some(OsStr::new("../../")));
    assert_eq!(top(b" \n"), None);
}

/// A caller on a stack of 256 KiB reads the deepest manifest the TOML parser takes and an admissions
/// file nested 992 levels deep, since [`on_stack`] parses and drops both on a thread of its own.
#[test]
fn a_caller_on_a_small_stack_reads_the_deepest_manifest_and_admissions_file() {
    let key = vec!["k"; 80].join(".");
    let mut value = "1".to_owned();
    for _ in 0..80 {
        value = format!("{{ {key} = {value} }}");
    }
    let manifest = format!("[package.metadata]\nx = {value}\n\n[[bench]]\nname = \"deep\"\n");
    let nested = format!(
        "{{\"admitted\": {}{}, \"admitted\": []}}",
        "[".repeat(991),
        "]".repeat(991)
    );
    let caller = std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(move || {
            let manifest = manifests::read(&manifest)
                .expect("the parser thread starts")
                .expect("the manifest is TOML");
            let admitted = on_stack(|| admissions(&nested))
                .expect("the reader thread starts")
                .expect("the admissions file holds its form");
            (manifest.targets, admitted.len())
        })
        .expect("the caller's thread starts");
    assert_eq!(
        caller.join().expect("the caller returns"),
        (vec![(Some("deep".to_owned()), None)], 0)
    );
}
