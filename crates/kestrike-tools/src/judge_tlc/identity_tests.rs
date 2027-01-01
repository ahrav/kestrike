//! The cases build a stored zip archive in memory for the manifest rules, and a scratch JDK tree with a
//! stand-in `bin/java` for the command's encoding rule.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::manifest_version;
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::install_digest::install_digest;
use crate::json::{self, Value};
use crate::judge_tlc::command::command;
use crate::judge_tlc::installed::installed;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

/// `crc32` initializes the register to all ones, applies the reflected polynomial `0xEDB88320`, and
/// returns the register's complement.
fn crc32(bytes: &[u8]) -> u32 {
    let mut register = u32::MAX;
    for byte in bytes {
        register ^= u32::from(*byte);
        for _ in 0..8 {
            let low = register & 1;
            register >>= 1;
            if low == 1 {
                register ^= 0xEDB8_8320;
            }
        }
    }
    !register
}

/// `stored` writes one method-0 member: the local header at offset 0, then the member data, then the
/// central directory, then the end record.
fn stored(name: &str, data: &[u8]) -> Vec<u8> {
    let size = u32::try_from(data.len()).expect("the member fits 32-bit sizes");
    let length = u16::try_from(name.len()).expect("the name fits 16 bits");
    let crc = crc32(data);
    let mut archive = Vec::new();
    archive.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
    for half in [20_u16, 0, 0, 0, 0] {
        archive.extend_from_slice(&half.to_le_bytes());
    }
    for word in [crc, size, size] {
        archive.extend_from_slice(&word.to_le_bytes());
    }
    archive.extend_from_slice(&length.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive.extend_from_slice(name.as_bytes());
    archive.extend_from_slice(data);
    let start = u32::try_from(archive.len()).expect("the directory's start fits 32 bits");
    let mut central = Vec::new();
    central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
    for half in [20_u16, 20, 0, 0, 0, 0] {
        central.extend_from_slice(&half.to_le_bytes());
    }
    for word in [crc, size, size] {
        central.extend_from_slice(&word.to_le_bytes());
    }
    for half in [length, 0, 0, 0, 0] {
        central.extend_from_slice(&half.to_le_bytes());
    }
    for word in [0_u32, 0] {
        central.extend_from_slice(&word.to_le_bytes());
    }
    central.extend_from_slice(name.as_bytes());
    let directory = u32::try_from(central.len()).expect("the directory fits 32 bits");
    archive.extend_from_slice(&central);
    archive.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    for half in [0_u16, 0, 1, 1] {
        archive.extend_from_slice(&half.to_le_bytes());
    }
    for word in [directory, start] {
        archive.extend_from_slice(&word.to_le_bytes());
    }
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive
}

const MANIFEST: &str = "META-INF/MANIFEST.MF";

fn version_of(manifest: &str) -> Option<String> {
    manifest_version(&stored(MANIFEST, manifest.as_bytes()))
        .unwrap_or_else(|error| panic!("{manifest:?}: {error}"))
}

/// U+001C to U+001F are white space to Python's `\s` and no line end to its `$`.
#[test]
fn the_manifest_version_drops_the_white_space_python_strips_before_the_line_feed() {
    let line = |rest: &str| {
        format!("Manifest-Version: 1.0\nImplementation-Version: {rest}\nMain-Class: tlc2.TLC\n")
    };
    let rows = [
        ("2.19", Some("2.19")),
        ("2.19\r", Some("2.19")),
        ("2.19 \t", Some("2.19")),
        ("2.19\u{1c}", Some("2.19")),
        ("2.19\u{1f}", Some("2.19")),
        ("2.19\u{85}", Some("2.19")),
        ("2.\u{1c}19", Some("2.\u{1c}19")),
        ("2.19\u{1c}Main: x", Some("2.19\u{1c}Main: x")),
        ("2.19\nImplementation-Version: 2.20", Some("2.19")),
    ];
    for (rest, wanted) in rows {
        assert_eq!(version_of(&line(rest)).as_deref(), wanted, "{rest:?}");
    }
    assert_eq!(version_of("Manifest-Version: 1.0\n"), None);
}

fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is made");
}

struct Ended {
    code: u8,
    err: String,
    evidence: PathBuf,
}

/// `identity_through` names the stand-in `<scratch>/jdk/bin/java` by a link `<scratch>/<java>`, whose
/// resolved path keeps the JDK tree's names UTF-8.
fn identity_through(scratch: &Scratch, java: &[u8]) -> Ended {
    let bin = scratch.0.join("jdk/bin");
    directory(&scratch.0.join("jdk"));
    directory(&bin);
    let target = bin.join("java");
    script(
        &target,
        "#!/bin/sh\nprintf '%s\\n' 'openjdk version \"21\"' >&2\n",
    );
    let link = scratch.0.join(OsStr::from_bytes(java));
    symlink(&target, &link).expect("the link is made");
    let jar = scratch.0.join("tla2tools.jar");
    let manifest = "Implementation-Version: 2.19\n";
    fs::write(&jar, stored(MANIFEST, manifest.as_bytes())).expect("the jar is written");
    let evidence = scratch.0.join("evidence");
    let mut words: Vec<OsString> = vec!["identity".into(), "--java".into(), link.into()];
    words.extend(["--jar".into(), jar.into(), "--evidence".into()]);
    words.push(evidence.clone().into());
    let environ: Environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let limit = Duration::from_secs(60);
    let code = command(&top, &words, &environ, limit, &mut out, &mut err);
    assert_eq!(out, b"");
    Ended {
        code,
        err: String::from_utf8(err).expect("the refusal is UTF-8"),
        evidence,
    }
}

fn recorded_java(evidence: &Path) -> Value {
    let text = fs::read_to_string(evidence.join("identity.json")).expect("the record reads");
    let Ok(Value::Object(record)) = json::parse(&text) else {
        panic!("the record is an object: {text}");
    };
    match record.get("java") {
        Some(Value::Object(java)) => java.get("path").cloned().expect("a path"),
        other => panic!("the record's java is an object: {other:?}"),
    }
}

#[test]
fn a_java_path_that_utf8_cannot_encode_writes_the_record_and_refuses_the_pins() {
    let scratch = Scratch::new("judge-tlc-identity-bytes");
    let ended = identity_through(&scratch, b"j\xff");
    assert_eq!(
        (ended.code, ended.err.as_str()),
        (
            1,
            "judge-tlc: the pin lines hold a lone surrogate, which UTF-8 cannot encode\n"
        )
    );
    let link = scratch.0.join(OsStr::from_bytes(b"j\xff"));
    assert_eq!(
        recorded_java(&ended.evidence),
        Value::String(Text::from_os(link.as_os_str()))
    );
    let text = fs::read_to_string(ended.evidence.join("identity.json")).expect("the record reads");
    assert!(text.contains("j\\udcff"), "{text}");
    assert!(!ended.evidence.join("pins.txt").exists());
    let scratch = Scratch::new("judge-tlc-identity-text");
    let ended = identity_through(&scratch, b"j-link");
    assert_eq!((ended.code, ended.err.as_str()), (0, ""));
    assert!(ended.evidence.join("pins.txt").exists());
}

#[test]
fn installed_refuses_a_jdk_directory_it_cannot_list_and_a_jar_that_is_no_regular_file() {
    let scratch = Scratch::new("judge-tlc-installed");
    let at = |name: &str| scratch.0.join(name);
    for name in ["verification", "verification/tlc", "jdk"] {
        directory(&at(name));
    }
    fs::write(at("jdk/release"), "21\n").expect("the tree's file is written");
    fs::write(at("tla.jar"), "a jar\n").expect("the jar is written");
    symlink("tla.jar", at("linked.jar")).expect("the link is made");
    let fifo = Command::new("mkfifo").arg(at("fifo.jar")).status();
    assert!(fifo.expect("mkfifo starts").success(), "the fifo is made");
    let digest = |tree: &Path| install_digest(tree).expect("the tree digests");
    let jdk = digest(&at("jdk")).sha256().to_owned();
    let declared = format!(
        r#"{{"java": {{"install": "{jdk}", "aarch64": {{"install": "{jdk}"}}}}, "jar": {{"sha256": "{}"}}}}"#,
        hexdigest(b"a jar\n")
    );
    fs::write(at("verification/tlc/expected.json"), &declared).expect("the registry is written");
    let ran = |words: &[&str], jar: &str| {
        let (top, jar) = (scratch.0.clone(), at(jar));
        let words: Vec<OsString> = words.iter().map(|word| at_or(word, &top)).collect();
        let (sent, received) = mpsc::channel();
        thread::spawn(move || {
            let words = [words, vec!["--jar".into(), jar.into()]].concat();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let limit = Duration::from_secs(60);
            let code = command(&top, &words, &Environ::new(), limit, &mut out, &mut err);
            let _ = sent.send((code, String::from_utf8(err).expect("the refusal is UTF-8")));
        });
        received
            .recv_timeout(Duration::from_secs(60))
            .expect("the command ends inside its bound")
    };
    let installed = ["installed", "--jdk", "/jdk"];
    let identity = ["identity", "--java", "/java", "--evidence", "/evidence"];
    let passed = (0, String::new());
    assert_eq!(ran(&installed, "tla.jar"), passed);
    assert_eq!(ran(&installed, "linked.jar"), passed);
    let fifo = at("fifo.jar");
    let refused = (
        2,
        format!("judge-tlc: {} is no regular file\n", fifo.display()),
    );
    assert_eq!(ran(&installed, "fifo.jar"), refused);
    assert_eq!(ran(&identity, "fifo.jar"), refused);
    let closed = at("jdk/closed");
    directory(&closed);
    fs::write(closed.join("added"), "unread\n").expect("the added file is written");
    fs::set_permissions(&closed, Permissions::from_mode(0o311)).expect("the mode is set");
    let (code, said) = ran(&installed, "tla.jar");
    fs::set_permissions(&closed, Permissions::from_mode(0o700)).expect("the mode is set");
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("Permission denied"), "{said}");
    assert!(said.contains("jdk/closed"), "{said}");
}

/// The JDK's tree is held to the digest of the host's architecture: the other one's tree is refused, and
/// so is a host of a third, by its name.
#[test]
fn a_jdk_s_tree_is_held_to_the_digest_of_the_host_s_own_architecture() {
    let scratch = Scratch::new("judge-tlc-architecture");
    let at = |name: &str| scratch.0.join(name);
    for name in ["verification", "verification/tlc", "x86_64", "aarch64"] {
        directory(&at(name));
    }
    fs::write(at("tla.jar"), "a jar\n").expect("the jar is written");
    let [own, other] = ["x86_64", "aarch64"].map(|name| {
        fs::write(at(name).join("release"), name).expect("the tree's file is written");
        let digest = install_digest(&at(name)).expect("the tree digests");
        digest.sha256().to_owned()
    });
    let declared = format!(
        r#"{{"java": {{"install": "{own}", "aarch64": {{"install": "{other}"}}}}, "jar": {{"sha256": "{}"}}}}"#,
        hexdigest(b"a jar\n")
    );
    fs::write(at("verification/tlc/expected.json"), &declared).expect("the registry is written");
    let ended = |host: &str, tree: &str| {
        let done = installed(&scratch.0, host, &at(tree), &at("tla.jar"));
        done.map_err(|refused| refused.to_string())
    };
    let differs = |tree: &str, found: &str, declared: &str| {
        let tree = at(tree);
        let tree = tree.display();
        Err(format!(
            "the JDK tree {tree} digests to {found}, declared {declared}"
        ))
    };
    assert_eq!(ended("x86_64", "x86_64"), Ok(()));
    assert_eq!(ended("aarch64", "aarch64"), Ok(()));
    assert_eq!(ended("x86_64", "aarch64"), differs("aarch64", &other, &own));
    assert_eq!(ended("aarch64", "x86_64"), differs("x86_64", &own, &other));
    let unknown = ended("riscv64", "x86_64").expect_err("a host with no archive");
    assert!(unknown.ends_with("and this host is riscv64"), "{unknown}");
}

fn at_or(word: &str, top: &Path) -> OsString {
    match word.strip_prefix('/') {
        Some(below) => top.join(below).into(),
        None => word.into(),
    }
}
