//! `workload-io2.json` pins `verification/measurement/targets/value-rules-io2.md` by SHA-256 under `inputs`, so the first `io2` seal fixes the value rules together with the workload.

use super::super::cell::tools::sha256_of;

#[derive(serde::Deserialize)]
struct Seal {
    kind: String,
    inputs: Vec<Input>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    path: String,
    sha256: String,
}

#[test]
fn each_input_the_io2_workload_s_seal_pins_holds_its_pinned_digest() {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    const BYTES: u64 = 4 << 20;
    const SEAL: &str = "verification/measurement/targets/workload-io2.json";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bounded = |path: &str| -> Vec<u8> {
        let mut options = std::fs::OpenOptions::new();
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let opened = options.read(true).custom_flags(flags).open(root.join(path));
        let file = opened.unwrap_or_else(|error| panic!("{path}: {error}"));
        let stated = file.metadata().expect("the opened file's status");
        let regular = stated.is_file() && stated.len() <= BYTES;
        assert!(regular, "{path}: no regular file of at most {BYTES} bytes");
        let mut bytes = Vec::new();
        let read = file.take(BYTES + 1).read_to_end(&mut bytes);
        let whole = matches!(read, Ok(len) if len as u64 <= BYTES);
        assert!(whole, "{path}: {read:?}");
        bytes
    };
    let sealed = bounded(SEAL);
    let sealed = std::str::from_utf8(&sealed).expect("a seal of UTF-8 text");
    let seal: Seal = serde_json::from_str(sealed).expect("a seal of a kind and its inputs");
    assert_eq!(seal.kind, "io2");
    assert!(!seal.inputs.is_empty(), "premise: the seal pins an input");
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let (mut pinned, mut differing) = (std::collections::BTreeSet::new(), Vec::new());
    for Input { path, sha256 } in &seal.inputs {
        let inside = path.split('/').all(|part| !matches!(part, "" | "." | ".."));
        assert!(inside, "{path}: a path out of the tree");
        assert!(pinned.insert(path), "{path}: pinned twice");
        assert!(sha256.len() == 64 && sha256.bytes().all(hex), "{path}");
        let found = sha256_of(&bounded(path));
        if found != *sha256 {
            differing.push(format!("{path}: {found}"));
        }
    }
    assert_eq!(differing, Vec::<String>::new(), "the inputs off their pins");
}
