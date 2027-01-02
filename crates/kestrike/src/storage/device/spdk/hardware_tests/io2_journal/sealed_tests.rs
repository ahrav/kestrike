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

/// The SHA-256 of the whole list `workload-io2.json`. The list keeps the bytes of the kind's standing seal. An append
/// that adds target rows alone leaves the list and this digest as they are. The list changes only in the commit of a new
/// seal of the kind or of an append that restates or adds its inputs, and that commit changes this digest.
const SEALED_LIST: &str = "3e0ea657b22e06a1acef3dba3c7cffe842613e7cb79b4d1386f500da88e60e37";

/// The inputs that changed behind the seal of the kind `io2`, each with the SHA-256 of its present bytes. The list
/// `workload-io2.json` keeps the digests of the sealed commit while a run of that seal is counted there. Each such file
/// passes the case below at the digest that this table states, and at no other.
const LATER: [(&str, &str); 21] = [
    (
        "crates/kestrike-tools/src/measure/fio.rs",
        "d20b9053847c2a6ed280e6bc93ceb8095ad9020e020c29fff2f2bcae79590111",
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
        "5647cf2548164cbe4b7e9c15ded3afe4f1d977c72006232bdfc8237a97843904",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/environment.rs",
        "c075b2b93003bc44d1174049f674bd008ca32eb0904870c6fb603c2f9ee8c135",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/executor.rs",
        "f248724a56df03eabc0d4befab10f12da7101ae0edbea7478f787c1a72b50658",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/mod.rs",
        "91db8d07dae5cf4066de27b5dcbf8b2658e372d6f1e6fd5eec14464fa74a7287",
    ),
    (
        "crates/kestrike-tools/src/tools/baseline_executor/overlay.rs",
        "ba38a3a0bd4f55fec4ff07d9f501485ba79927f0c16c58a77b99e6f7ea4f5390",
    ),
    (
        "crates/kestrike-tools/src/tools/measure_judge.rs",
        "089f24d0e19ae2c9e12e8381dc84c321cb4c47736462f41c9dbe02e2ff707344",
    ),
    (
        "crates/kestrike-tools/src/tools/measure_tape.rs",
        "f9900a9de33f31fd9933b5e95e7f21956b98cce698f0022d0522eacb05536497",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md",
        "2005694d2ad647e2a90ca60977096f0900e8f7f489f4e1a8e958680eb6d69bd9",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/cell_form.rs",
        "197c1392d5a496988b27832143151b3345692f88f71c245f641a7a42b0540c30",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/cell_form.start.rs",
        "f986477ed25dc1cb1ae9bbc20b2552c83b09b35485223bdd9f94ea80c329f7a9",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/characterize.rs",
        "bc4c3cc598576c91ae00ba12020d4c9f4abdfa351c2d66c11537357f763169f2",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/judged.rs",
        "e8e434fb24c94048715bdf6e3a0d3337baafe06fcd812343412e43334869f85e",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/measure.rs",
        "d8e3366316aaa2ab64bf8c18b8e785afb4d7ae53bfb0b227ed96204552ffa36f",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/pass.rs",
        "22e1baa40c1bd1ce931dcc631ebd3b9004944c187a57987e4f3dd2a9e16bbb81",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/relay.rs",
        "e00c012ff208d1e3691b82a864a35c1ad41f149938cfc3fe0652fe9235717891",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/stand.rs",
        "7e6b2039d14d3bf62bcbcfff57e33f0541ccb31e0f721bbe54463e13fbf50c92",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2/tenure.rs",
        "43c88adc99f7cf4cb298a9c5ed6fbcff807b1b671244fee99890fda050b46567",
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
    assert_eq!(sha256_of(&sealed), SEALED_LIST, "{SEAL}");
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
