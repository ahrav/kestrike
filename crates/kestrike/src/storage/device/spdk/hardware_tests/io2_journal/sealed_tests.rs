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

/// The inputs that changed behind the seal of the kind `io2`, each with the SHA-256 of its present bytes. The list
/// `workload-io2.json` keeps the digests of the sealed commit while a run of that seal is counted there. Each such file
/// passes the case below at the digest that this table states, and at no other.
const LATER: [(&str, &str); 14] = [
    (
        "crates/kestrike-tools/src/measure/fio.rs",
        "d146825f216e5e1b05a75cb7d19eeb0f816379d2551ca0fd886cce0494613415",
    ),
    (
        "crates/kestrike-tools/src/measure/input.rs",
        "23b4d5eeb2534470a7df01cd0a1ddacaa1439f52e21030204378a964f7f84d3b",
    ),
    (
        "crates/kestrike-tools/src/measure/samples.rs",
        "04bf9b3f80a62c9e868c263370ec8c350714e0d4df044ac164a40fbe2b3d80a0",
    ),
    (
        "crates/kestrike-tools/src/measure/tape.rs",
        "9a2581b304ae0a936803b4476af32102f3dbe2b107e118c93d8c26d1f16e3889",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/compiled.rs",
        "8106431686ebeb2393bcddeff7b8c3eca22655063397152b00a02c6803f3df38",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/environment.rs",
        "23b409cc9c9baa078e02fa4d0e02028e93571780ea7ba8443b6c336628f4c967",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/executor.rs",
        "f248724a56df03eabc0d4befab10f12da7101ae0edbea7478f787c1a72b50658",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/mod.rs",
        "f43fea246ba7a0145d5ae5d12c8084007b78c6efe7f350d4581dbd9e0b89d26f",
    ),
    (
        "crates/kestrike-tools/src/tools/measure_judge.rs",
        "a51a4c95732c39ce5c12a7744968915fd9b228e485524e07af979c71f9cde3bb",
    ),
    (
        "crates/kestrike-tools/src/tools/measure_tape.rs",
        "f9900a9de33f31fd9933b5e95e7f21956b98cce698f0022d0522eacb05536497",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md",
        "d8fac90e672e3a84ab3a09e313d5fba3ba1328322a002dbb2250964cf48bdcd7",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/characterize.rs",
        "66a4869acf7397e521510a5dba55c9177fe4f6fc8e906d30e8dc0f9bd558a38e",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/measure.rs",
        "50ec18e86c2cf01afccbe3f7c4aca32cac66ab1d2613ecfdc370f3234fa77872",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/stand.rs",
        "20ee4e294b8fab97f8dbfbe5a25b0cd0994d381c109c496eb8812bfe13d39126",
    ),
];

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
        let later = LATER.iter().find(|(moved, _)| moved == path);
        assert!(
            later.is_none_or(|(_, digest)| digest != sha256),
            "{path}: no later digest"
        );
        if found != later.map_or(sha256.as_str(), |(_, digest)| *digest) {
            differing.push(format!("{path}: {found}"));
        }
    }
    let held = |moved: &str| pinned.iter().any(|path| path.as_str() == moved);
    let unlisted = LATER.iter().filter(|(moved, _)| !held(moved));
    assert_eq!(
        unlisted.count(),
        0,
        "a later digest of a file the seal does not pin"
    );
    assert_eq!(differing, Vec::<String>::new(), "the inputs off their pins");
}
