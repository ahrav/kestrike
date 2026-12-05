//! The tests check `role_environment` for each `environment_rows` entry of `run_recorded.json` and
//! `readiness_wait` for every role in the committed manifest against the lane's recorded results.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::LazyLock;

use super::{
    OBSERVER_OPERATIONS, Supplied, environment_digest, overlaid, readiness_wait, role_environment,
};
use crate::gameday::test_support::within_deadline;
use crate::hardware_lane::{OBSERVER_SECONDS, manifest_path, read_checked};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let text = include_str!("../../tests/hardware_run/run_recorded.json");
    match json::parse(text).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

fn object(value: Option<&Value>) -> &Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

fn superuser() -> bool {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() == 0 }
}

fn arranged(scratch: &Path, row: &Object) -> String {
    let path = string(row.get("path"));
    let name = Path::new(&path)
        .file_name()
        .expect("a row names a file")
        .to_owned();
    let target = if row.get("link").is_some() {
        scratch.join("owner.env")
    } else {
        scratch.join(&name)
    };
    if let Some(Value::Object(file)) = row.get("file") {
        if file.get("directory").is_some() {
            fs::create_dir(&target).expect("the directory is made");
        } else if file.get("fifo").is_some() {
            let made = std::ffi::CString::new(target.as_os_str().as_bytes()).expect("no NUL");
            // SAFETY: `mkfifo` reads the NUL-terminated path `made` owns and makes one FIFO.
            assert_eq!(
                unsafe { libc::mkfifo(made.as_ptr(), 0o600) },
                0,
                "the FIFO is made"
            );
        } else {
            let bytes = match (file.get("text"), file.get("hex")) {
                (Some(Value::String(text)), None) => text.to_string().into_bytes(),
                (None, Some(Value::String(hex))) => {
                    let digits = hex.to_string();
                    (0..digits.len())
                        .step_by(2)
                        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits"))
                        .collect()
                }
                other => panic!("a file holds a text or hex digits, not {other:?}"),
            };
            fs::write(&target, bytes).expect("the file is written");
            if let Some(Value::Integer(mode)) = file.get("mode") {
                let mode: u32 = mode.to_string().parse().expect("a mode");
                fs::set_permissions(&target, fs::Permissions::from_mode(mode))
                    .expect("the mode is set");
            }
        }
    }
    if let Some(Value::String(link)) = row.get("link") {
        symlink(link.to_string(), scratch.join(&name)).expect("the link is made");
    }
    path.replace(
        "<state>",
        scratch.to_str().expect("the scratch path is UTF-8"),
    )
}

#[test]
fn every_recorded_role_environment_row_gives_the_lane_s_pairs_or_refusal() {
    let mut differing = Vec::new();
    let mut skipped = Vec::new();
    for row in array(DOCUMENT.get("environment_rows")) {
        let row = object(Some(row));
        let name = string(row.get("name"));
        let mode = row
            .get("file")
            .and_then(|file| object(Some(file)).get("mode"));
        if mode.is_some() && superuser() {
            skipped.push(name);
            continue;
        }
        let scratch = Scratch::new("hardware-run-environment");
        let path = arranged(&scratch.0, row);
        let label = row
            .get("label")
            .map(|label| Text::from(string(Some(label))));
        let result = object(row.get("result"));
        let wanted = match (result.get("pairs"), result.get("refused")) {
            (Some(Value::Array(pairs)), None) => Ok(pairs
                .iter()
                .map(|pair| {
                    let pair = array(Some(pair));
                    (
                        Text::from(string(pair.first())),
                        Text::from(string(pair.get(1))),
                    )
                })
                .collect::<Vec<_>>()),
            (None, Some(refused)) => Err(Text::from(
                string(Some(refused)).replace("<state>", scratch.0.to_str().expect("UTF-8")),
            )),
            other => panic!("a result holds pairs or a refusal, not {other:?}"),
        };
        let (read, role) = (path.clone(), row.get("role").cloned());
        let read_label = label.clone();
        let got = within_deadline(&format!("{name}: the read of {path}"), move || {
            let supplied = match (&role, &read_label) {
                (Some(Value::Object(role)), Some(label)) => Some(Supplied { role, label }),
                _ => None,
            };
            role_environment(std::ffi::OsStr::new(&read), supplied)
        });
        if let Some(Value::Object(file)) = row.get("file")
            && file.get("mode").is_some()
        {
            let target = scratch.0.join("owner.env");
            fs::set_permissions(&target, fs::Permissions::from_mode(0o600))
                .expect("the mode is set");
        }
        if got != wanted {
            differing.push(format!("{name}: {got:?}, not {wanted:?}"));
        }
    }
    assert!(
        differing.is_empty(),
        "rows differ:\n{}",
        differing.join("\n")
    );
    let unreadable: &[&str] = if superuser() {
        &["an unreadable file"]
    } else {
        &[]
    };
    assert_eq!(
        skipped, unreadable,
        "the rows a missing permission holds are skipped under the superuser alone"
    );
}

fn committed_profiles() -> Object {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut document, _) = read_checked(&manifest_path(&top), crate::fixtures::close)
        .expect("the committed manifest is checked");
    match document.remove("profiles") {
        Some(Value::Object(profiles)) => profiles,
        other => panic!("the profiles are an object, not {other:?}"),
    }
}

fn wait(profiles: &Object, profile: &str, role: &str) -> f64 {
    readiness_wait(object(profiles.get(profile)), &Text::from(role)).expect("the wait reads")
}

#[test]
fn every_role_of_the_committed_manifest_waits_as_the_lane_records() {
    let profiles = committed_profiles();
    let mut differing = Vec::new();
    for row in array(DOCUMENT.get("readiness_wait")) {
        let row = object(Some(row));
        let (profile, role) = (string(row.get("profile")), string(row.get("role")));
        let wanted: f64 = json::text(row.get("seconds").expect("a row holds its seconds"))
            .parse()
            .expect("the seconds are a number");
        let got = wait(&profiles, &profile, &role);
        if got.to_bits() != wanted.to_bits() {
            differing.push(format!("{profile}/{role}: {got}, not {wanted}"));
        }
    }
    assert!(
        differing.is_empty(),
        "rows differ:\n{}",
        differing.join("\n")
    );
}

#[test]
fn the_wait_counts_every_predecessor_case_deadline_and_its_observer_waits() {
    let profiles = committed_profiles();
    let allowance = f64::from(OBSERVER_OPERATIONS) * OBSERVER_SECONDS;
    assert_eq!(wait(&profiles, "host-pair", "client"), 1800.0 + allowance);
    assert_eq!(
        wait(&profiles, "host-pair-two-owners", "client-a"),
        2.0 * (1800.0 + allowance)
    );
    assert_eq!(wait(&profiles, "host-pair", "owner"), 0.0);
}

#[test]
fn a_wait_that_meets_a_loop_or_an_absent_role_is_refused() {
    let profile = |text: &str| match json::parse(text).expect("the profile is JSON") {
        Value::Object(profile) => profile,
        other => panic!("an object, not {other:?}"),
    };
    let looped = profile(
        r#"{"roles": {"a": {"after": "b", "cases": []}, "b": {"after": "a", "cases": []}}}"#,
    );
    assert_eq!(
        readiness_wait(&looped, &Text::from("a")),
        Err(Text::from("role a waits on itself"))
    );
    let absent = profile(r#"{"roles": {"a": {"after": "z", "cases": []}}}"#);
    assert_eq!(
        readiness_wait(&absent, &Text::from("a")),
        Err(Text::from(
            "role a: no role 'z' stands in the profile's roles"
        ))
    );
}

#[test]
fn the_environment_digest_is_the_sha256_of_a_read_of_its_own() {
    let scratch = Scratch::new("hardware-run-digest");
    let path = scratch.0.join("owner.env");
    fs::write(&path, "KESTRIKE_A=1\n").expect("the file is written");
    assert_eq!(
        environment_digest(path.as_os_str()),
        Ok(Text::from(crate::python::hexdigest(b"KESTRIKE_A=1\n")))
    );
    let absent = scratch.0.join("absent.env");
    assert_eq!(
        environment_digest(absent.as_os_str()),
        Err(Text::from(format!(
            "FileNotFoundError: [Errno 2] No such file or directory: '{}'",
            absent.display()
        )))
    );
}

#[test]
fn a_pair_of_the_file_wins_over_the_process_s_value_and_a_name_it_lacks_keeps_the_process_s() {
    let os = |text: &str| std::ffi::OsString::from(text);
    let environ = vec![
        (os("PATH"), os("/bin")),
        (os("KESTRIKE_PEER"), os("process")),
        (os("KESTRIKE_KEPT"), os("process")),
        (os("KESTRIKE_PEER"), os("later")),
    ];
    let pairs = vec![
        (Text::from("KESTRIKE_PEER"), Text::from("file")),
        (Text::from("KESTRIKE_NEW"), Text::from("1")),
    ];
    assert_eq!(
        overlaid(&environ, pairs),
        vec![
            (os("PATH"), os("/bin")),
            (os("KESTRIKE_PEER"), os("file")),
            (os("KESTRIKE_KEPT"), os("process")),
            (os("KESTRIKE_NEW"), os("1")),
        ]
    );
    let escaped = Text::from_os(std::ffi::OsStr::from_bytes(b"\x80"));
    assert_eq!(
        overlaid(&Vec::new(), vec![(Text::from("KESTRIKE_A"), escaped)]),
        vec![(
            os("KESTRIKE_A"),
            std::ffi::OsStr::from_bytes(b"\x80").to_os_string()
        )],
        "a value's escaped byte is written as the byte"
    );
    assert_eq!(
        overlaid(&environ, Vec::new()),
        vec![
            (os("PATH"), os("/bin")),
            (os("KESTRIKE_PEER"), os("process")),
            (os("KESTRIKE_KEPT"), os("process")),
        ]
    );
}

#[test]
fn the_environment_digest_reads_across_a_whole_block_and_its_tail() {
    let scratch = Scratch::new("hardware-run-blocks");
    let path = scratch.0.join("owner.env");
    let mut bytes = vec![b'a'; 1 << 20];
    bytes.extend_from_slice(b"KESTRIKE_A=tail\n");
    fs::write(&path, &bytes).expect("the file is written");
    assert_eq!(
        environment_digest(path.as_os_str()),
        Ok(Text::from(crate::python::hexdigest(&bytes)))
    );
}
