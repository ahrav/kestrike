use std::ffi::OsString;

use kestrike_tools::guest_binder::TEST;
use kestrike_tools::json::Object;
use kestrike_tools::python::{hexdigest, repr_3_9};

use super::fixture::{BUNDLED, Fixture, made, refusal_codes, replaced, success};
use super::*;
use crate::chaos_receipt_replay::defaulted;
use crate::guest_binder::LATER_CASE;
use crate::pre_push_checks::push::{Run, signal, which};
use crate::restart::{executable, shell_word};

const MEASUREMENT: &str = "verification/qemu/measurement.json";
const TCG_MEASUREMENT: &str = concat!(
    "{\"domain\":\"qemu\",\"date\":\"2026-10-16\",",
    "\"host\":{\"machine\":\"x86_64\",\"runners\":[\"kestrike-heavy-1\",\"kestrike-heavy-2\"],\"accel\":\"tcg\"},",
    "\"guest\":{\"cpus\":2,\"memory_mib\":2048,\"backing_mib\":64},\"cpus\":4,\"memory_mib\":12288,",
    "\"handshake_seconds\":40,\"run_seconds\":20,\"build_peak_rss_mib\":3500,\"peak_rss_mib\":3000}",
);
const BASE: &[u8] = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\x4b\x4a\x2c\x4e\x55\xc8\xcc\xcb\x2c\x29\x4a\xcc\x4d\x2b\x06\x00\xbc\x0f\x77\x53\x0e\x00\x00\x00";
const EXE: &str = "target/kestrike-0123abcd";
const EXECUTABLE: &[u8] = b"\x7fELF the library test executable";
const INPUTS: &str = "guest-inputs.env";
const HEADER: &str = "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123abcd)";

type Env = Vec<(&'static str, OsString)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Pass,
    Absent,
    Empty,
    Unmeasured,
    ForeignHeader,
    Unknown,
    Repeated,
    CarriageReturn,
    ForeignInstall,
    ForeignArchives,
    Unprotected,
    Unbound,
    Unreleased,
    Crash,
    Rejected,
    Cancel,
}

fn output_path() -> String {
    let record = file(top().join(format!("{GENERATED}/installs/{PORTABLE}")));
    let output = Regex::new("(?m)^Output: ([0-9a-f]{16})$")
        .unwrap()
        .captures(&record)
        .unwrap();
    format!("{GENERATED}/outputs/{}", &output[1])
}

fn artifact(fx: &Fixture, case: Case) -> Value {
    let line = |path: &str, pattern: &str| {
        Regex::new(pattern)
            .unwrap()
            .captures(&file(top().join(path)))
            .unwrap()[1]
            .to_owned()
    };
    let record = format!("{GENERATED}/installs/{PORTABLE}");
    let bindings = format!("{}/bindings.rs", output_path());
    let mut reference = Object::new();
    for (key, value) in [
        ("target", line(&record, r"(?m)^Target: (\S+)\. ")),
        ("rustflags", "-Ctarget-cpu=x86-64-v2".into()),
        (
            "generated",
            if case == Case::ForeignInstall {
                "x86_64-unknown-linux-gnu-native"
            } else {
                PORTABLE
            }
            .into(),
        ),
        (
            "header_digest",
            if case == Case::ForeignHeader {
                "f".repeat(64)
            } else {
                line(&record, "(?m)^Header digest: ([0-9a-f]{64})$")
            },
        ),
        (
            "generator_digest",
            line(&bindings, "(?m)^// Generator digest: ([0-9a-f]{64})$"),
        ),
        (
            "archives",
            if case == Case::ForeignArchives {
                "b".repeat(64)
            } else {
                fx.archives_digest()
            },
        ),
        (
            "install",
            fx.lane
                .path("install")
                .into_os_string()
                .into_string()
                .unwrap(),
        ),
        ("source", "qualified envelope build 12".into()),
    ] {
        reference.insert(key, Value::String(value.into()));
    }
    if case != Case::Unprotected {
        reference.insert("archives_sha256", Value::String(fx.rows_digest().into()));
    }
    Value::Object(reference)
}

fn measured(fx: &Fixture, case: Case) -> Value {
    let fallback = || TCG_MEASUREMENT.to_owned();
    if case == Case::Unmeasured {
        return parsed(TCG_MEASUREMENT);
    }
    let text = if top().join(MEASUREMENT).try_exists().unwrap() {
        file(top().join(MEASUREMENT))
    } else {
        fallback()
    };
    let measurement = parsed(&text);
    let guest_starts = matches!(
        case,
        Case::Pass | Case::Unprotected | Case::Unbound | Case::Unreleased | Case::Crash
    );
    let text = if guest_starts
        && string(member(&measurement, "host"), "accel") == "kvm"
        // SAFETY: The path is a NUL-terminated static string and the mask is passed by value.
        && unsafe { libc::access(c"/dev/kvm".as_ptr(), libc::R_OK | libc::W_OK) != 0 }
    {
        fallback()
    } else {
        text
    };
    fx.write(&format!("top/{MEASUREMENT}"), &text);
    parsed(&text)
}

fn guest_inputs(fx: &Fixture, case: Case, accel: &str) -> Env {
    let qemu = fx.lane.path("qemu-system-x86_64");
    executable(&qemu, include_str!("../guest_binder/qemu"));
    fx.write("bzImage", b"bzImage");
    assert_ne!(BASE.len() % 4, 0);
    fx.write("initrd.img", BASE);
    fx.write("artifact.json", json::line(&artifact(fx, case)));
    let path = fx.lane.path(INPUTS);
    let content = match case {
        Case::Empty => String::new(),
        Case::Unknown => "KESTRIKE_GUEST_QEMU=/bin/true\nKESTRIKE_GUEST_BOGUS=1\n".into(),
        Case::Repeated => "KESTRIKE_GUEST_QEMU=/bin/true\nKESTRIKE_GUEST_QEMU=/bin/false\n".into(),
        Case::CarriageReturn => "KESTRIKE_GUEST_QEMU=/bin/true\r\n".into(),
        _ => {
            let (comment, qemu) = if case == Case::Rejected {
                ("", Path::new("/etc/hostname"))
            } else {
                (
                    "# the platform owner's guest inputs\n",
                    Path::new(qemu.file_name().unwrap()),
                )
            };
            format!(
                "{comment}KESTRIKE_GUEST_QEMU={}\nKESTRIKE_GUEST_KERNEL={}\nKESTRIKE_GUEST_INITRD={}\nKESTRIKE_GUEST_ARTIFACT={}\n",
                qemu.display(),
                fx.lane.path("bzImage").display(),
                fx.lane.path("initrd.img").display(),
                fx.lane.path("artifact.json").display()
            )
        }
    };
    fx.write(INPUTS, format!("{content}KESTRIKE_GUEST_ACCEL={accel}\n"));
    if case == Case::Absent {
        std::fs::remove_file(&path).unwrap();
    }
    let cpio = fx.lane.bin().join("cpio");
    if !cpio.exists() {
        std::os::unix::fs::symlink(which("cpio"), cpio).expect("the link to cpio is made");
    }
    let state = fx.lane.path("fake-state");
    made(&state);
    let mode = match case {
        Case::Unbound => "unbound",
        Case::Unreleased => "unreleased",
        Case::Crash => "crash",
        _ => "pass",
    };
    let mut search = fx.lane.dir().as_os_str().to_owned();
    search.push(":");
    search.push(fx.lane.led_by(&fx.lane.bin()));
    vec![
        ("PATH", search),
        ("KESTRIKE_GUEST_INPUTS", path.into()),
        ("FAKE_STATE", state.into()),
        ("FAKE_GUEST", mode.into()),
        ("FAKE_NAMESPACE_CASE", LATER_CASE.into()),
        ("FAKE_TEST", TEST.into()),
    ]
}

fn suite(fx: &Fixture) {
    let registry = parsed(&file(top().join("scripts/test-registry.json")));
    let ignores = ignored(&registry, "kestrike", &["ordinary"]);
    let fill: Vec<_> = (0..2471usize.checked_sub(ignores.len()).unwrap())
        .map(|index| format!("storage::filler_tests::case_{index}"))
        .collect();
    let names: Vec<_> = fill
        .iter()
        .map(String::as_str)
        .chain(ignores.iter().copied())
        .collect();
    fx.write("stub-list.txt", listing(&[(HEADER, &names)]));
    fx.write("stub-ignored.txt", listing(&[(HEADER, &ignores)]));
    let exe = fx.lane.path(EXE);
    fx.write(EXE, EXECUTABLE);
    let exe = json::text(&Value::String(exe.to_str().unwrap().into()));
    fx.write("stub-build.txt", format!(concat!(
        "{{\"reason\":\"build-script-executed\"}}\n",
        "{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"kestrike\"}},\"profile\":{{\"test\":true}},\"executable\":{}}}\n",
        "{{\"reason\":\"build-finished\",\"success\":true}}\n",
    ), exe));
}

fn run(fx: &Fixture, case: Case) -> (Run, Value, Value, Option<Vec<u8>>) {
    let (env, measured, inputs) = setup(fx, case);
    let (lane, credit) = attempt(fx, &env, i32::from(case != Case::Pass));
    (lane, credit, measured, inputs)
}

fn setup(fx: &Fixture, case: Case) -> (Env, Value, Option<Vec<u8>>) {
    fx.native_with("x86-64-v2", &BUNDLED, false, false, None);
    let measured = measured(fx, case);
    let host = member(&measured, "host");
    let mut env = guest_inputs(fx, case, string(host, "accel"));
    let inputs = std::fs::read(fx.lane.path(INPUTS)).ok();
    suite(fx);
    env.extend([
        ("STUB_LIST", fx.lane.path("stub-list.txt").into()),
        ("STUB_IGNORED", fx.lane.path("stub-ignored.txt").into()),
        ("STUB_BUILD", fx.lane.path("stub-build.txt").into()),
        ("STUB_ENV", fx.lane.path("cargo-calls.txt").into()),
        ("GITHUB_RUN_ATTEMPT", "3".into()),
        ("GITHUB_RUN_ID", "70".into()),
        ("RUNNER_NAME", strings(member(host, "runners"))[0].into()),
    ]);
    (env, measured, inputs)
}

fn attempt(fx: &Fixture, env: &[(&'static str, OsString)], expected: i32) -> (Run, Value) {
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    let lane = fx.lane.run_within(command, Duration::from_secs(180));
    let credit = fx.credit("qemu", expected, env);
    (lane, credit)
}

fn lane_minutes() -> [u64; 2] {
    let script = file(top().join(SCRIPT));
    ["HANDSHAKE", "RUN"].map(|name| minutes(&script, "QEMU", name))
}

fn assert_initrd(fx: &Fixture, envelope: &Value, record: &Value) {
    let combined = fx.lane.bytes(&fx.lane.path("evidence/guest-initrd.img"));
    assert!(combined.starts_with(BASE));
    let appended = &combined[BASE.len()..];
    let padding = appended.iter().take_while(|&&byte| byte == 0).count();
    let start = BASE.len().checked_add(padding).unwrap();
    assert_eq!(
        (
            start % 4,
            combined.get(start..start.checked_add(6).unwrap())
        ),
        (0, Some(b"070701".as_slice())),
        "the appended archive is off a 4-byte boundary"
    );
    let archive = fx
        .lane
        .tree()
        .create_held(Path::new("appended.cpio"), &combined[start..])
        .expect("write the appended archive to an owned file");
    let archive_path = crate::rust_lane::tree::child_access(&archive);
    let mut cpio = fx.lane.command("bash");
    cpio.args([
        "-c",
        "exec cpio -itv --numeric-uid-gid --quiet < \"$1\"",
        "bash",
    ])
    .arg(&archive_path);
    let listed = fx.lane.run(cpio);
    success(&listed);
    let entries: Vec<_> = listed
        .stdout
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect();
    let installed = "usr/lib/kestrike/kestrike-tests";
    let matches: Vec<_> = entries
        .iter()
        .filter(|line| line.last() == Some(&installed))
        .collect();
    assert_eq!(matches.len(), 1, "{listed:?}");
    assert_eq!(matches[0].first(), Some(&"-rwxr-xr-x"), "{listed:?}");
    let mut extract = fx.lane.command("bash");
    extract
        .args([
            "-c",
            "exec cpio -i --to-stdout --quiet -- \"$2\" < \"$1\"",
            "bash",
        ])
        .arg(&archive_path)
        .arg(installed);
    let extracted = crate::restart::bounded(extract, LIMIT);
    assert!(extracted.status.success(), "{extracted:?}");
    assert_eq!(extracted.stdout, EXECUTABLE, "installed executable bytes");
    for (path, supplied) in [(EXE, EXECUTABLE), ("initrd.img", BASE)] {
        assert_eq!(
            fx.lane.bytes(&fx.lane.path(path)),
            supplied,
            "the lane left {path} as the fixture supplied it"
        );
    }
    assert!(
        entries
            .iter()
            .all(|line| line.get(2..4) == Some(&["0", "0"])),
        "the appended entries are root's in the guest: {listed:?}"
    );
    assert_eq!(
        string(member(envelope, "executable"), "sha256"),
        hexdigest(EXECUTABLE)
    );
    let initrd = string(member(envelope, "initrd"), "sha256");
    assert_eq!(initrd, hexdigest(&combined));
    assert_eq!(
        string(member(member(record, "inputs"), "initrd"), "sha256"),
        initrd
    );
}

#[test]
fn the_qemu_lane_credits_the_guest_domain_from_the_harness_record_and_the_envelope() {
    let fx = Fixture::new();
    let (lane, credit, measured, inputs) = run(&fx, Case::Pass);
    success(&lane);
    refusal_codes(&credit, &[], "QEMU pass");
    let catalog = parsed(&file(top().join("verification/obligations.json")));
    let obligations: Vec<_> = array(member(&catalog, "records"))
        .iter()
        .filter(|r| string(r, "job") == "qemu")
        .map(|r| string(r, "id"))
        .collect();
    assert_eq!(strings(member(&credit, "obligations")), obligations);
    assert_eq!(number(&credit, "executions"), 1);
    let inventory = parsed(&file(top().join(INVENTORY)));
    let qemu = member(&inventory, "qemu");
    let guest = member(qemu, "tests");
    let namespace = array(member(qemu, "namespace_cases"));
    let receipt = parsed(&fx.lane.read("evidence/receipt.json"));
    assert_eq!(string(&receipt, "completion"), "completed");
    assert_eq!(string(member(&receipt, "selection"), "cfg"), "qemu");
    assert_eq!(member(&receipt, "executed"), guest);
    let envelope = member(&receipt, "qualified");
    let record = member(&receipt, "guest");
    let host = member(envelope, "host");
    let accel = string(member(&measured, "host"), "accel");
    assert_eq!(
        [
            string(envelope, "domain"),
            string(envelope, "attempt"),
            string(envelope, "run"),
            string(host, "accel")
        ],
        ["qemu", "3", "70", accel]
    );
    assert_eq!(string(member(envelope, "artifact"), "generated"), PORTABLE);
    assert_eq!(
        string(envelope, "install"),
        format!("{GENERATED}/installs/{PORTABLE}")
    );
    assert_eq!(
        string(envelope, "generated"),
        std::fs::canonicalize(&fx.root)
            .unwrap()
            .join(output_path())
            .to_str()
            .unwrap()
    );
    let mut uname = fx.lane.command("uname");
    uname.arg("-r");
    let kernel = fx.lane.run(uname);
    success(&kernel);
    assert_eq!(string(host, "kernel"), kernel.stdout.trim_end());
    let inputs = inputs.expect("the fixture wrote the guest inputs");
    assert_eq!(
        string(member(envelope, "inputs"), "sha256"),
        hexdigest(&inputs)
    );
    assert_eq!(
        fx.lane.bytes(&fx.lane.path(INPUTS)),
        inputs,
        "the lane left the guest inputs as the fixture wrote them"
    );
    let reports = strings(member(record, "reports"));
    let last = format!(
        "namespace {} passed",
        string(namespace.last().unwrap(), "id")
    );
    assert_eq!(
        [
            string(record, "outcome"),
            string(record, "run_attempt"),
            reports[0],
            reports.last().unwrap()
        ],
        ["qualified pass", "3", "default refused", last.as_str()]
    );
    assert_eq!(
        member(member(record, "cleanup"), "backing_removed"),
        &Value::Bool(true)
    );
    assert_eq!(&parsed(&fx.lane.read("evidence/guest.json")), record);
    let output = fx.lane.read("evidence/run.txt");
    assert!(
        output.starts_with(&format!(
            "     Running unittests src/lib.rs ({})\n",
            fx.lane.path(EXE).display()
        )),
        "{:?}",
        output.lines().next()
    );
    assert_initrd(&fx, envelope, record);
    assert_eq!(
        string(host, "runner"),
        strings(member(member(&measured, "host"), "runners"))[0]
    );
    let pins = fx.lane.read("evidence/pins.txt");
    contains(&pins, "- RUSTFLAGS=-Ctarget-cpu=x86-64-v2");
    contains(
        &pins,
        &format!(
            "- artifact reference archives_sha256 {}: the SHA-256 of its install's archive rows\n",
            fx.rows_digest()
        ),
    );
    assert!(!pins.contains("unprotected"), "{pins}");
    assert_eq!(
        string(member(envelope, "native"), "archives_sha256"),
        fx.rows_digest()
    );
    assert_eq!(
        string(member(&receipt, "inputs"), "native-archive-rows.txt"),
        fx.rows_digest()
    );
    assert!(
        matches!(&credit, Value::Object(credit) if credit.get("unprotected").is_none()),
        "{credit:?}"
    );
    let id = strings(guest)[0];
    contains(
        &output,
        &format!("test {id} ... guest-binder: default refused\n"),
    );
    let [handshake, run] = lane_minutes();
    let replay = fx.lane.read("evidence/replay.txt");
    contains(
        &replay,
        &format!(
            "--qemu {} --kernel ",
            fx.lane.path("qemu-system-x86_64").display()
        ),
    );
    contains(
        &replay,
        &format!(
            "--accel {accel} --memory-mib 2048 --cpus 2 --backing-mib 64 --handshake-seconds {} --deadline-seconds {}",
            seconds(handshake),
            seconds(run)
        ),
    );
    contains(
        &replay,
        &format!(
            "--initrd {}",
            fx.lane.path("evidence/guest-initrd.img").display()
        ),
    );
    contains(&pins, "- guest inputs ");
    let summary = fx.summarized("qemu");
    let member_seconds = namespace.iter().fold(0usize, |sum, row| {
        sum.checked_add(number(row, "deadline_seconds"))
            .and_then(|partial| partial.checked_add(number(qemu, "member_drain_seconds")))
            .unwrap()
    });
    let handshake_seconds = repr_3_9(member(&measured, "handshake_seconds"));
    let run_seconds = repr_3_9(member(&measured, "run_seconds"));
    for line in [
        "### Guest binder in a disposable QEMU guest: selection credited".into(),
        format!("- 1 of 1 guest cases executed by exact ID among the ignored cases of kestrike, 2470 filtered out; \u{60}{id}\u{60}"),
        "- guest outcome qualified pass; reports ['default refused', 'controller 0000:00:04.0".into(),
        "- identity: volume vol-0123456789abcdef0, instance i-0123456789abcdef0, model QEMU NVMe Ctrl, pci 1b36:0010; QEMU emulator version 9.2.0 (fake)".into(),
        format!("- attempt 3; artifact {PORTABLE} target {TARGET}"),
        format!("- deadlines: handshake {handshake}m, at least 4 times the measured {handshake_seconds} s; run {run}m, at least 10 times the measured {run_seconds} s plus the namespace members' {member_seconds} s"),
    ] { contains(&summary, &line); }
}

fn seconds(minutes: u64) -> u64 {
    minutes.checked_mul(60).unwrap()
}

const FOREIGN_ROWS: &str = "the artifact reference's archives_sha256 was refused: ";
const UNPROTECTED: &str = "the envelope holds no native.archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it";

fn reasons(credit: &Value) -> Vec<String> {
    array(member(credit, "refusals"))
        .iter()
        .map(|row| string(row, "reason").to_owned())
        .collect()
}

fn private_copies(fx: &Fixture) -> Vec<String> {
    std::fs::read_dir(fx.lane.path("tmp"))
        .expect("the lane's temporary directory lists")
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("guest-reference."))
        .collect()
}

/// A reference that holds `archives_sha256` binds the row of each archive of its install. A
/// `libisal.a` rebuilt behind such a reference ends the lane before any build, while the
/// reference's `archives` still equals the digest of the SPDK and DPDK rows.
#[test]
fn the_qemu_lane_refuses_a_bundled_archive_rebuilt_under_a_reference_that_holds_archives_sha256() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let published = (fx.archives_digest(), fx.rows_digest());
    fx.rebuild("libisal.a");
    assert_eq!(fx.archives_digest(), published.0);
    assert_ne!(fx.rows_digest(), published.1);
    let (lane, _) = attempt(&fx, &env, 1);
    assert_eq!(lane.code, Some(1), "{lane:?}");
    let failure = fx.lane.read("evidence/failure.txt");
    contains(
        &failure,
        &format!(
            "{FOREIGN_ROWS}the artifact's archives_sha256 {} differs from {}, the SHA-256 of the archive rows in ",
            published.1,
            fx.rows_digest()
        ),
    );
    assert!(
        !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
        "the refusal came before any build"
    );
}

#[test]
fn the_qemu_lane_names_a_reference_that_omits_archives_sha256_unprotected_and_goes_on() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Unprotected);
    fx.rebuild("libisal.a");
    let (lane, credit) = attempt(&fx, &env, 0);
    success(&lane);
    refusal_codes(&credit, &[], "a reference that omits archives_sha256");
    let pins = fx.lane.read("evidence/pins.txt");
    contains(
        &pins,
        "- artifact reference holds no archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it\n",
    );
    assert!(
        !pins.contains("artifact reference archives_sha256"),
        "{pins}"
    );
    let receipt = parsed(&fx.lane.read("evidence/receipt.json"));
    let native = member(member(&receipt, "qualified"), "native");
    assert!(
        matches!(native, Value::Object(native) if native.get("archives_sha256").is_none()),
        "{native:?}"
    );
    assert_eq!(string(native, "archives"), fx.archives_digest());
    assert_eq!(string(&credit, "unprotected"), UNPROTECTED);
    contains(
        &fx.lane.read("summary.md"),
        &format!("- qemu: {UNPROTECTED}\n"),
    );
    replaced(
        &fx.lane.path("evidence/native-archive-rows.txt"),
        b"no row\n",
    );
    let credit = fx.credit("qemu", 1, &env);
    assert_eq!(
        reasons(&credit),
        ["line 1 of native-archive-rows.txt is no Archive row"]
    );
}

#[test]
fn the_verifier_refuses_archive_rows_changed_behind_the_envelope_and_names_an_older_envelope_unprotected()
 {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let (lane, credit) = attempt(&fx, &env, 0);
    success(&lane);
    refusal_codes(&credit, &[], "QEMU pass");
    let rows = fx.lane.path("evidence/native-archive-rows.txt");
    let measured = fx.lane.bytes(&rows);
    let named = fx.rows_digest();
    assert_eq!(hexdigest(&measured), named);
    let listed = String::from_utf8(measured.clone()).expect("the rows are UTF-8");
    let row = listed
        .lines()
        .find(|row| row.ends_with("  libisal.a"))
        .expect("the rows hold the row of libisal.a");
    let other = format!("Archive: {}  libisal.a", "0".repeat(64));
    let changed = listed.replacen(row, &other, 1).into_bytes();
    assert_eq!(changed.len(), measured.len());
    replaced(&rows, &changed);
    let credit = fx.credit("qemu", 1, &env);
    refusal_codes(&credit, &["unqualified"], "changed archive rows");
    assert_eq!(
        reasons(&credit),
        [format!(
            "the envelope's archives_sha256 {named} is not {}, the SHA-256 of the native-archive-rows.txt the receipt binds",
            hexdigest(&changed)
        )]
    );
    let envelope = fx.lane.path("evidence/qualified.json");
    let written = fx.lane.read("evidence/qualified.json");
    let member_line = format!("    \"archives_sha256\": \"{named}\",\n");
    contains(&written, &member_line);
    let unpinned = |digest: &str| {
        format!(
            "the envelope names archives_sha256 {digest}, and no line of the receipt's tool.provenance states it as the artifact reference's"
        )
    };
    let moved = hexdigest(&changed);
    replaced(&envelope, written.replacen(&named, &moved, 1).as_bytes());
    let credit = fx.credit("qemu", 1, &env);
    assert_eq!(reasons(&credit), [unpinned(&moved)]);
    let malformed = b"no row\n";
    replaced(&rows, malformed);
    let claimed = hexdigest(malformed);
    replaced(&envelope, written.replacen(&named, &claimed, 1).as_bytes());
    let credit = fx.credit("qemu", 1, &env);
    assert_eq!(
        reasons(&credit),
        [
            "line 1 of native-archive-rows.txt is no Archive row".to_owned(),
            unpinned(&claimed)
        ]
    );
    replaced(&rows, &measured);
    replaced(&envelope, written.replacen(&member_line, "", 1).as_bytes());
    let credit = fx.credit("qemu", 1, &env);
    assert_eq!(
        reasons(&credit),
        [
            "the receipt binds native-archive-rows.txt and the envelope holds no native.archives_sha256"
        ]
    );
    std::fs::remove_file(&rows).expect("the rows file is removed");
    let credit = fx.credit("qemu", 1, &env);
    assert_eq!(
        reasons(&credit),
        [
            "the receipt's tool.provenance holds a line for the artifact reference's archives_sha256, and the receipt binds no digest of native-archive-rows.txt"
        ]
    );
    let stated = fx.lane.read("evidence/pins.txt");
    let line = format!(
        "- artifact reference archives_sha256 {named}: the SHA-256 of its install's archive rows\n"
    );
    contains(&stated, &line);
    replaced(
        &fx.lane.path("evidence/pins.txt"),
        stated.replacen(&line, "", 1).as_bytes(),
    );
    let credit = fx.credit("qemu", 0, &env);
    refusal_codes(&credit, &[], "evidence written before the member");
    assert_eq!(string(&credit, "unprotected"), UNPROTECTED);
}

#[test]
fn the_qemu_lane_still_refuses_a_listed_archive_rebuilt_under_a_reference_that_omits_archives_sha256()
 {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Unprotected);
    let published = fx.archives_digest();
    fx.rebuild("librte_eal.a");
    assert_ne!(fx.archives_digest(), published);
    let (lane, _) = attempt(&fx, &env, 1);
    assert_eq!(lane.code, Some(1), "{lane:?}");
    contains(
        &fx.lane.read("evidence/failure.txt"),
        "not the archives its reference names",
    );
}

/// The lane ends before any build when a present `archives_sha256` is `null`, `""`, or `7`.
#[test]
fn the_qemu_lane_refuses_an_archives_sha256_that_is_null_empty_or_a_number() {
    for member in [
        "\"archives_sha256\": null",
        "\"archives_sha256\": \"\"",
        "\"archives_sha256\": 7",
    ] {
        let fx = Fixture::new();
        let (env, _, _) = setup(&fx, Case::Unprotected);
        let reference = fx.lane.read("artifact.json");
        let edited = reference.replacen('{', &format!("{{{member}, "), 1);
        replaced(&fx.lane.path("artifact.json"), edited.as_bytes());
        let (lane, _) = attempt(&fx, &env, 1);
        assert_eq!(lane.code, Some(1), "{member}: {lane:?}");
        contains(
            &fx.lane.read("evidence/failure.txt"),
            &format!(
                "{FOREIGN_ROWS}the artifact reference {} holds an archives_sha256 that is no SHA-256 digest",
                fx.lane.path("artifact.json").display()
            ),
        );
        assert!(
            !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
            "{member}: the refusal came before any build"
        );
        assert_eq!(private_copies(&fx), [] as [&str; 0], "{member}");
    }
}

#[test]
fn the_qemu_lane_refuses_missing_inputs_an_unmeasured_runner_a_foreign_artifact_and_each_failed_guest()
 {
    use Case::*;
    for (case, failure, codes) in [
        (
            Absent,
            Some("is missing; the platform owner provisions it"),
            None,
        ),
        (Empty, Some("sets no KESTRIKE_GUEST_QEMU"), None),
        (Unmeasured, Some("unreadable measurement"), None),
        (ForeignHeader, Some("artifact's header_digest"), None),
        (Unknown, Some("unknown input BOGUS"), None),
        (Repeated, Some("sets KESTRIKE_GUEST_QEMU twice"), None),
        (CarriageReturn, Some("holds a carriage return"), None),
        (
            ForeignInstall,
            Some("not the install record its reference names"),
            None,
        ),
        (
            ForeignArchives,
            Some("not the archives its reference names"),
            None,
        ),
        (
            Unbound,
            None,
            Some(
                [
                    "selection-refused",
                    "raw-failed",
                    "unqualified",
                    "missing-result",
                ]
                .as_slice(),
            ),
        ),
        (
            Unreleased,
            None,
            Some(&["selection-refused", "unqualified"]),
        ),
        (
            Crash,
            None,
            Some(&[
                "selection-refused",
                "zero-executions",
                "unqualified",
                "missing-result",
            ]),
        ),
        (
            Rejected,
            None,
            Some(&[
                "unbound-input",
                "selection-refused",
                "zero-executions",
                "unqualified",
                "missing-result",
            ]),
        ),
    ] {
        let fx = Fixture::new();
        let (lane, credit, _, _) = run(&fx, case);
        assert_ne!(lane.code, Some(0), "{lane:?}");
        if let Some(failure) = failure {
            contains(&fx.lane.read("evidence/failure.txt"), failure);
            if !matches!(case, Unmeasured | ForeignHeader) {
                assert!(
                    !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
                    "the refusal came before any build"
                );
            }
        }
        if matches!(case, Unmeasured | ForeignHeader) {
            assert!(
                !fx.lane.path("evidence/guest.txt").try_exists().unwrap(),
                "the refusal came before the guest ran"
            );
        }
        if let Some(codes) = codes {
            refusal_codes(&credit, codes, "QEMU guest refused");
        }
        if case == Rejected {
            contains(
                &fx.lane.read("evidence/guest.txt"),
                "rejected input: --qemu /etc/hostname is not an executable file",
            );
            assert_eq!(fx.lane.read("evidence/exit.txt"), "2\n");
        }
    }
}

fn replaced_rows(fx: &Fixture, found: &str) -> String {
    format!(
        "the archive rows in {} have the SHA-256 {}, and the run measured {}",
        fx.lane.path("evidence/native-archive-rows.txt").display(),
        hexdigest(found.as_bytes()),
        fx.rows_digest()
    )
}

/// The reference holds the SHA-256 of the published install's rows. The lane measures a rebuilt
/// `libisal.a`, and the published rows replace `native-archive-rows.txt` before the lane's check.
/// The lane ends before any build, because the file's SHA-256 differs from the digest the lane
/// measured.
#[test]
fn the_qemu_lane_refuses_the_published_rows_placed_behind_its_measurement_of_a_rebuilt_archive() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let published = fx.rows();
    fx.rebuild("libisal.a");
    fx.replace_rows_before("lane-read artifact-rows", &published);
    let (lane, _) = attempt(&fx, &env, 1);
    assert_eq!(lane.code, Some(1), "{lane:?}");
    contains(
        &fx.lane.read("evidence/failure.txt"),
        &format!("{FOREIGN_ROWS}{}", replaced_rows(&fx, &published)),
    );
    assert!(
        !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
        "the refusal came before any build"
    );
}

/// Well-formed rows with an extra `libother.a` entry replace `native-archive-rows.txt` after the
/// lane checks the file and before the envelope writer reads it. The envelope writer refuses the
/// file for a reference that holds `archives_sha256` and for one that omits it.
#[test]
fn the_qemu_envelope_is_refused_over_rows_replaced_behind_the_lane_s_check() {
    for case in [Case::Pass, Case::Unprotected] {
        let fx = Fixture::new();
        let (env, _, _) = setup(&fx, case);
        let other = format!("{}Archive: {}  libother.a\n", fx.rows(), "0".repeat(64));
        fx.replace_rows_before("qualified-envelope qemu", &other);
        let (lane, _) = attempt(&fx, &env, 1);
        assert_eq!(lane.code, Some(1), "{lane:?}");
        contains(
            &fx.lane.read("evidence/failure.txt"),
            &format!(
                "the qualified envelope was refused: qualified-envelope: {}",
                replaced_rows(&fx, &other)
            ),
        );
        assert!(
            !fx.lane
                .path("evidence/qualified.json")
                .try_exists()
                .unwrap(),
            "the lane wrote no envelope"
        );
    }
}

#[test]
fn the_qemu_lane_reads_its_copy_of_a_reference_replaced_behind_its_start() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let first = fx.lane.read("artifact.json");
    let Value::Object(mut later) = artifact(&fx, Case::Unprotected) else {
        panic!("the reference is an object");
    };
    for (name, value) in [
        ("rustflags", "-Ctarget-cpu=x86-64-v3"),
        ("source", "qualified envelope build 13"),
    ] {
        later.insert(name, Value::String(value.into()));
    }
    let later = json::line(&Value::Object(later));
    fx.write("later.json", &later);
    fx.copy_before(
        "json-field",
        &fx.lane.path("later.json"),
        &fx.lane.path("artifact.json"),
    );
    let (lane, credit) = attempt(&fx, &env, 0);
    success(&lane);
    refusal_codes(&credit, &[], "a reference replaced behind the lane's copy");
    assert_eq!(fx.lane.read("artifact.json"), later);
    let pins = fx.lane.read("evidence/pins.txt");
    contains(&pins, "- RUSTFLAGS=-Ctarget-cpu=x86-64-v2\n");
    contains(
        &pins,
        &format!(
            "- artifact reference archives_sha256 {}: the SHA-256 of its install's archive rows\n",
            fx.rows_digest()
        ),
    );
    let envelope = parsed(&fx.lane.read("evidence/qualified.json"));
    let copied = parsed(&first);
    let Value::Object(record) = member(&envelope, "artifact") else {
        panic!("the envelope's artifact is an object");
    };
    assert_eq!(record.len(), 8, "{record:?}");
    for (name, value) in record.iter() {
        let name = name.to_str().expect("a member's name is UTF-8");
        assert_eq!(value, member(&copied, name), "{name}");
    }
    assert_eq!(string(&envelope, "rustflags"), "-Ctarget-cpu=x86-64-v2");
    assert_eq!(
        string(member(&envelope, "native"), "archives_sha256"),
        fx.rows_digest()
    );
    assert!(
        !fx.lane
            .path("evidence/artifact-reference.json")
            .try_exists()
            .unwrap(),
        "the evidence holds no copy of the reference"
    );
    assert_eq!(private_copies(&fx), [] as [&str; 0]);
}

#[derive(Clone, Copy, Debug)]
enum Input {
    File,
    Artifact,
    Kernel,
    Initrd,
    Emulator,
}

impl Input {
    /// `names` returns the input's label in a refusal and its file name in the fixture.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::File => ("the guest inputs file", INPUTS),
            Self::Artifact => ("the artifact reference", "artifact.json"),
            Self::Kernel => ("the guest kernel", "bzImage"),
            Self::Initrd => ("the guest initrd", "initrd.img"),
            Self::Emulator => ("the guest emulator", "qemu-system-x86_64"),
        }
    }
}

/// `stored` locates the fixture file; `named` is the path the lane resolves.
fn provisioned_at(
    fx: &Fixture,
    env: &mut Env,
    input: Input,
    stored: &str,
    named: &str,
) -> (std::path::PathBuf, Vec<u8>) {
    let (_, first) = input.names();
    let (from, to, named) = (
        fx.lane.path(first),
        fx.lane.path(stored),
        fx.lane.path(named),
    );
    let bytes = std::fs::read(&from).expect("the fixture's input reads");
    made(to.parent().expect("the stored path has a directory"));
    std::fs::rename(&from, &to).expect("the input moves");
    let inputs = env
        .iter_mut()
        .find(|(name, _)| *name == "KESTRIKE_GUEST_INPUTS")
        .expect("the fixture names the inputs file");
    if matches!(input, Input::File) {
        inputs.1 = named.clone().into();
        return (named, bytes);
    }
    let at = std::path::PathBuf::from(&inputs.1);
    let value = match input {
        Input::Emulator => first.to_owned(),
        _ => from.display().to_string(),
    };
    let (old, new) = (format!("={value}\n"), format!("={}\n", named.display()));
    let text = file(&at);
    contains(&text, &old);
    replaced(&at, text.replacen(&old, &new, 1).as_bytes());
    (named, bytes)
}

fn through(fx: &Fixture, input: Input, named: &Path) -> String {
    format!(
        "{} {} resolves through the evidence directory {}, where the lane writes and removes files; provision it outside that directory\n",
        input.names().0,
        named.display(),
        fx.lane.path("evidence").display()
    )
}

const UNCREDITED: &str = "{\"verdict\": \"refused\", \"credited\": false, \"code\": 1, \"reason\": \"an earlier attempt\"}\n";

/// Each input path resolves through the evidence directory, even when the file is stored elsewhere.
#[test]
fn an_input_in_the_evidence_directory_is_refused_and_stays_in_place_beside_no_earlier_record() {
    use Input::{Artifact, Emulator, File, Initrd, Kernel};
    let report = "evidence/report.json";
    for (input, stored, named) in [
        (File, "evidence/pins.txt", "evidence/pins.txt"),
        (Artifact, "evidence/artifact.json", "evidence/artifact.json"),
        (Artifact, report, report),
        (Kernel, "evidence/build.txt", "evidence/build.txt"),
        (Kernel, "evidence/summary.md", "evidence/summary.md"),
        (
            Initrd,
            "evidence/guest-initrd.img",
            "evidence/guest-initrd.img",
        ),
        (
            Initrd,
            "evidence/guest/initrd.img",
            "evidence/guest/initrd.img",
        ),
        (
            Artifact,
            "evidence/guest/artifact-reference.json",
            "evidence/guest/artifact-reference.json",
        ),
        (Kernel, "store/bzImage", "evidence/run.txt/bzImage"),
        (Emulator, "evidence/failure.txt", "evidence/failure.txt"),
        (Emulator, "evidence/qemu-system-x86_64", ""),
    ] {
        let fx = Fixture::new();
        let (mut env, _, _) = setup(&fx, Case::Pass);
        fx.write("evidence/qualified.json", "an earlier attempt\n");
        if stored != report {
            fx.write(report, UNCREDITED);
        }
        let linked = stored.starts_with("store/");
        if linked {
            std::os::unix::fs::symlink("../store", fx.lane.path("evidence/run.txt"))
                .expect("the linked directory is made");
        }
        let (path, bytes) = if named.is_empty() {
            let (from, to) = (fx.lane.path(input.names().1), fx.lane.path(stored));
            let bytes = std::fs::read(&from).expect("the emulator reads");
            std::fs::rename(&from, &to).expect("the emulator moves");
            let search = env.iter_mut().find(|(name, _)| *name == "PATH");
            let search = search.expect("the fixture sets PATH");
            let mut led = fx.lane.path("evidence").into_os_string();
            led.push(":");
            led.push(&search.1);
            search.1 = led;
            (to, bytes)
        } else {
            provisioned_at(&fx, &mut env, input, stored, named)
        };
        let mut command = fx.command(&["qemu"]);
        command.envs(env.iter().cloned());
        if named.ends_with("summary.md") {
            command.env("GITHUB_STEP_SUMMARY", &path);
        }
        let lane = fx.lane.run_within(command, Duration::from_secs(180));
        let kept = std::fs::read(&path).expect("the input reads");
        let credit = fx.credit("qemu", if linked { 2 } else { 1 }, &env);
        assert_eq!(member(&credit, "credited"), &Value::Bool(false), "{stored}");
        assert_eq!(lane.code, Some(1), "{stored}: {lane:?}");
        let sentence = through(&fx, input, &path);
        contains(&lane.stdout, &format!("::error::{sentence}"));
        if !named.ends_with("failure.txt") {
            assert_eq!(fx.lane.read("evidence/failure.txt"), sentence, "{stored}");
        }
        assert_eq!(kept, bytes, "{stored}");
        let left: Vec<&str> = ["qualified.json", "report.json", "list.txt"]
            .into_iter()
            .filter(|name| {
                let record = fx.lane.path(&format!("evidence/{name}"));
                record != path && record.try_exists().unwrap()
            })
            .collect();
        assert_eq!(left, [] as [&str; 0], "{stored}: earlier records stand");
        if !linked && stored != report {
            assert_eq!(string(&credit, "completion"), "tool failure", "{stored}");
        }
        assert_eq!(private_copies(&fx), [] as [&str; 0], "{stored}");
    }
}

#[test]
fn a_refused_start_gives_an_earlier_credited_attempt_no_credit() {
    let fx = Fixture::new();
    let (mut env, _, _) = setup(&fx, Case::Pass);
    let (lane, credit) = attempt(&fx, &env, 0);
    success(&lane);
    refusal_codes(&credit, &[], "the earlier attempt");
    let place = "evidence/kernel.img";
    let (kernel, _) = provisioned_at(&fx, &mut env, Input::Kernel, place, place);
    let sentence = through(&fx, Input::Kernel, &kernel);
    let place = "evidence/failure.txt";
    for emulator in [false, true] {
        let script = emulator.then(|| provisioned_at(&fx, &mut env, Input::Emulator, place, place));
        let (lane, credit) = attempt(&fx, &env, 1);
        assert_eq!(lane.code, Some(1), "{emulator}: {lane:?}");
        contains(&lane.stdout, &format!("::error::{sentence}"));
        assert!(
            !fx.lane.path("evidence/report.json").try_exists().unwrap(),
            "{emulator}: the earlier attempt's report stands"
        );
        let detail = match &script {
            Some((_, bytes)) => String::from_utf8(bytes.clone()).expect("the script is UTF-8"),
            None => sentence.clone(),
        };
        assert_eq!(fx.lane.read(place), detail, "{emulator}");
        assert_eq!(
            (string(&credit, "completion"), member(&credit, "credited")),
            ("tool failure", &Value::Bool(false)),
            "{emulator}: {credit:?}"
        );
    }
}

#[test]
fn a_refused_inputs_file_leaves_each_file_it_names_in_place() {
    for row in ["an unknown name", "a carriage return", "no copy"] {
        let fx = Fixture::new();
        let (mut env, _, _) = setup(&fx, Case::Pass);
        fx.write("evidence/qualified.json", "an earlier attempt\n");
        let (input, place) = match row {
            "no copy" => (Input::Artifact, "evidence/pins.txt"),
            _ => (Input::Kernel, "evidence/run.txt"),
        };
        let (path, bytes) = provisioned_at(&fx, &mut env, input, place, place);
        let inputs = fx.lane.path(INPUTS);
        let text = file(&inputs);
        let failure = match row {
            "an unknown name" => {
                replaced(
                    &inputs,
                    format!("KESTRIKE_GUEST_BOGUS=1\n{text}").as_bytes(),
                );
                "the guest inputs file names an unknown input BOGUS\n".to_owned()
            }
            "a carriage return" => {
                replaced(&inputs, text.replace('\n', "\r\n").as_bytes());
                "the guest inputs file holds a carriage return; write it with Unix line ends\n"
                    .to_owned()
            }
            _ => {
                env.push(("RUNNER_TEMP", fx.lane.path("absent").into()));
                format!(
                    "the lane could not copy the guest inputs file {} into a directory of its own\n",
                    inputs.display()
                )
            }
        };
        let (lane, credit) = attempt(&fx, &env, 1);
        assert_eq!(lane.code, Some(1), "{row}: {lane:?}");
        assert_eq!(fx.lane.read("evidence/failure.txt"), failure, "{row}");
        assert_eq!(
            std::fs::read(&path).expect("the named file reads"),
            bytes,
            "{row}"
        );
        assert!(
            !fx.lane
                .path("evidence/qualified.json")
                .try_exists()
                .unwrap(),
            "{row}: qualified.json of an earlier attempt stands"
        );
        assert_eq!(string(&credit, "completion"), "tool failure", "{row}");
    }
}

/// A startup file leaves `QEMU_REFERENCE` as a reference to `input`, a local name of the lane's function. The
/// cleanup behind a refused inputs file sets `input` to each path that the file names, the last line's last:
/// a directory of the caller here. The lane's head clears the reference, so the exit trap removes the lane's
/// own copies, and the directory that the last line names stays.
#[test]
fn a_reference_name_left_as_a_reference_to_a_local_of_the_lane_removes_the_lane_s_copies_alone() {
    let fx = Fixture::new();
    let (mut env, _, _) = setup(&fx, Case::Pass);
    fx.write("named/kept", "kept\n");
    let named = fx.lane.path("named");
    let inputs = fx.lane.path(INPUTS);
    let text = file(&inputs);
    replaced(
        &inputs,
        format!("{text}KESTRIKE_GUEST_BOGUS={}\n", named.display()).as_bytes(),
    );
    fx.write("startup", "declare -n QEMU_REFERENCE=input\n");
    env.push(("BASH_ENV", fx.lane.path("startup").into()));
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    let lane = fx.lane.run_within(command, Duration::from_secs(180));
    assert_eq!(
        std::fs::read_to_string(named.join("kept")).ok().as_deref(),
        Some("kept\n"),
        "the directory the inputs file names: {lane:?}"
    );
    assert_eq!(private_copies(&fx), [] as [&str; 0], "{lane:?}");
    assert_eq!(lane.code, Some(1), "{lane:?}");
    assert_eq!(
        fx.lane.read("evidence/failure.txt"),
        "the guest inputs file names an unknown input BOGUS\n",
        "{lane:?}"
    );
}

#[test]
fn a_refused_start_leaves_a_link_that_a_provisioned_path_names_and_whose_target_is_missing() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    made(&fx.lane.path("evidence"));
    let link = fx.lane.path("evidence/run.txt");
    std::os::unix::fs::symlink("../absent", &link).expect("the link is made");
    let inputs = fx.lane.path(INPUTS);
    let old = format!("={}\n", fx.lane.path("bzImage").display());
    let text = file(&inputs);
    contains(&text, &old);
    let named = format!("={}\n", link.display());
    replaced(&inputs, text.replacen(&old, &named, 1).as_bytes());
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    let lane = fx.lane.run_within(command, Duration::from_secs(180));
    assert_eq!(lane.code, Some(1), "{lane:?}");
    assert_eq!(
        fx.lane.read("evidence/failure.txt"),
        through(&fx, Input::Kernel, &link)
    );
    assert_eq!(
        std::fs::read_link(&link).ok(),
        Some(std::path::PathBuf::from("../absent"))
    );
}

#[test]
fn a_link_at_a_file_the_lane_writes_is_replaced_and_the_input_it_names_keeps_its_bytes() {
    use std::os::unix::fs::MetadataExt;
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    made(&fx.lane.path("evidence"));
    let rows = [
        ("guest-initrd.img", "initrd.img"),
        ("build.txt", "bzImage"),
        ("guest.txt", "qemu-system-x86_64"),
        ("native.txt", "artifact.json"),
    ];
    let mut provisioned = Vec::new();
    for (name, input) in rows {
        let entry = fx.lane.path(&format!("evidence/{name}"));
        if name == "native.txt" {
            std::fs::hard_link(fx.lane.path(input), &entry).expect("the second name is made");
        } else {
            std::os::unix::fs::symlink(format!("../{input}"), &entry).expect("the link is made");
        }
        provisioned.push(std::fs::read(fx.lane.path(input)).expect("the input reads"));
    }
    let (lane, credit) = attempt(&fx, &env, 0);
    success(&lane);
    refusal_codes(&credit, &[], "links at files the lane writes");
    for ((name, input), bytes) in rows.into_iter().zip(provisioned) {
        assert_eq!(
            std::fs::read(fx.lane.path(input)).expect("the input reads"),
            bytes,
            "{input}"
        );
        let entry = std::fs::symlink_metadata(fx.lane.path(&format!("evidence/{name}")))
            .expect("the lane wrote the file");
        assert_eq!(
            (entry.file_type().is_file(), entry.nlink()),
            (true, 1),
            "{name}"
        );
    }
}

const CREDITED: &str = "{\"verdict\": \"credited\", \"baseline\": \"0123456789abcdef0123456789abcdef01234567\", \"targets\": {}, \"reason\": \"\"}\n";

#[test]
fn a_stop_ahead_of_the_lane_s_removal_is_held_until_an_earlier_credited_report_is_unlinked() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    fx.write("evidence/report.json", CREDITED);
    let mut fifo = fx.lane.command("mkfifo");
    fifo.arg(fx.lane.path("evidence/exit.txt"));
    success(&fx.lane.run(fifo));
    let (judging, sent) = (fx.lane.path("judging"), fx.lane.path("sent"));
    let launcher = fx.root.join("scripts/tool.sh");
    let hook = format!(
        "if [ \"$1 ${{2-}}\" = 'lane-read provisioned-apart' ]; then\n  : > {}\n  for _ in $(seq 600); do [ ! -e {} ] || break; sleep 0.1; done\nfi\nexec ",
        shell_word(&judging),
        shell_word(&sent),
    );
    replaced(
        &launcher,
        file(&launcher).replacen("exec ", &hook, 1).as_bytes(),
    );
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    defaulted(&mut command, &[libc::SIGTERM]);
    let child = fx.lane.start(command);
    let begun = std::time::Instant::now();
    while !judging.try_exists().unwrap() {
        assert!(!child.ended(), "the lane ended ahead of its tool start");
        assert!(begun.elapsed() < TWO_MINUTES, "the lane started no tool");
        std::thread::sleep(Duration::from_millis(20));
    }
    signal(child.pid(), libc::SIGTERM);
    fx.write("sent", "");
    let (status, stdout, stderr) = child.wait(Duration::from_secs(60));
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert!(
        !fx.lane.path("evidence/report.json").try_exists().unwrap(),
        "the earlier attempt's report stands behind the stop"
    );
    let exit = fx.lane.path("evidence/exit.txt");
    let record = std::fs::symlink_metadata(&exit).expect("the exit record stands");
    assert!(record.file_type().is_file(), "{:?}", record.file_type());
    assert_eq!(fx.lane.read("evidence/exit.txt"), "143\n");
    let summary = fx.summarized("qemu");
    let heading = summary.lines().next().unwrap_or_default();
    assert_eq!(
        (heading, summary.contains("selection credited")),
        ("### Guest binder in a disposable QEMU guest: red", false),
        "{summary}"
    );
    assert_eq!(private_copies(&fx), [] as [&str; 0]);
}

/// A stand-in for `mktemp` in the QEMU lane. For the template of the lane's reference directory it makes the
/// directory with the program `STUB_REAL` names, writes its own process ID to the file `STUB_HELD` names and
/// prints the directory's name once the file `STUB_SENT` names stands, which it looks for 6,000 times, 10 ms
/// apart: a signal that ends it in between leaves a directory whose name nobody read. Each other call starts
/// that program with the call's own words.
const HELD_MKTEMP: &str = r#"#!/bin/bash
case "$*" in
  *guest-reference.*)
    made=$("$STUB_REAL" "$@") || exit 1
    printf '%s\n' "$$" > "$STUB_HELD.new" && mv "$STUB_HELD.new" "$STUB_HELD" || exit 1
    for _ in {1..6000}; do [ ! -e "$STUB_SENT" ] || break; sleep 0.01; done
    printf '%s\n' "$made"
    exit 0 ;;
esac
exec "$STUB_REAL" "$@"
"#;

/// The QEMU lane holds a stop from its start until it has unlinked the earlier records. A stop reaches the
/// lane and its `mktemp` while `mktemp` has made the reference directory and has not printed its name.
/// `mktemp` runs with the lane's two stop signals ignored and prints the name, and the lane leaves the stop
/// held. The stop then runs where the lane lets it go: the earlier report is unlinked, the exit trap removes
/// the directory, and the lane writes 143 to `exit.txt` and exits 143.
#[test]
fn a_held_stop_between_the_making_of_the_reference_directory_and_its_naming_leaves_none_behind() {
    let fx = Fixture::new();
    let (mut env, _, _) = setup(&fx, Case::Pass);
    fx.write("evidence/report.json", CREDITED);
    executable(&fx.lane.bin().join("mktemp"), HELD_MKTEMP);
    let (held, sent) = (fx.lane.path("held"), fx.lane.path("sent"));
    env.extend([
        ("STUB_REAL", fx.lane.path("shell/mktemp").into()),
        ("STUB_HELD", held.clone().into()),
        ("STUB_SENT", sent.into()),
    ]);
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    defaulted(&mut command, &[libc::SIGTERM]);
    let child = fx.lane.start(command);
    let begun = std::time::Instant::now();
    while !held.try_exists().unwrap() {
        assert!(!child.ended(), "the lane ended ahead of its mktemp");
        assert!(begun.elapsed() < TWO_MINUTES, "the lane started no mktemp");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(private_copies(&fx).len(), 1, "the directory stands unnamed");
    let stand_in: u32 = fx.lane.read("held").trim().parse().expect("a process ID");
    signal(child.pid(), libc::SIGTERM);
    signal(stand_in, libc::SIGTERM);
    fx.write("sent", "");
    let (status, stdout, stderr) = child.wait(Duration::from_secs(60));
    assert_eq!(private_copies(&fx), [] as [&str; 0], "{stdout}{stderr}");
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert!(
        !fx.lane.path("evidence/report.json").try_exists().unwrap(),
        "the earlier attempt's report stands behind the stop"
    );
    assert_eq!(fx.lane.read("evidence/exit.txt"), "143\n");
}

const EARLIER: [&str; 24] = [
    "exit.txt",
    "failure.txt",
    "pins.txt",
    "list.txt",
    "ignored.txt",
    "selection.json",
    "qualified.json",
    "replay.txt",
    "run.txt",
    "report.json",
    "guest.json",
    "native-archive-rows.txt",
    "envelope.txt",
    "receipt.json",
    "credit.json",
    "build.txt",
    "guest-initrd.img",
    "guest.txt",
    "pkg-config.txt",
    "measure.txt",
    "native.txt",
    "native-archives.txt",
    "native-configure.txt",
    "native-lineage.txt",
];

/// Each file in `EARLIER` exists when the lane starts on an inputs file that `guest_inputs`
/// refuses. The lane removes every file in `EARLIER` before it fails with the refusal of
/// `guest_inputs`.
#[test]
fn refused_inputs_leave_no_file_of_an_earlier_attempt() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Unknown);
    for name in EARLIER {
        fx.write(&format!("evidence/{name}"), "an earlier attempt\n");
    }
    let mut command = fx.command(&["qemu"]);
    command.envs(env.iter().cloned());
    let lane = fx.lane.run_within(command, Duration::from_secs(180));
    assert_eq!(lane.code, Some(1), "{lane:?}");
    assert_eq!(
        fx.lane.read("evidence/failure.txt"),
        "the guest inputs file names an unknown input BOGUS\n"
    );
    for name in EARLIER.into_iter().filter(|name| *name != "failure.txt") {
        let path = fx.lane.path(&format!("evidence/{name}"));
        assert!(
            !path.try_exists().unwrap(),
            "{name} of an earlier attempt stands"
        );
    }
}

/// The fixture's launcher exits with status 126 or 127 for `lane-read artifact-rows`. A lane that
/// treats every nonzero status of `artifact-rows` as a refusal reports a refused
/// `archives_sha256` with an empty reason.
#[test]
fn a_launcher_that_fails_for_a_word_of_lane_read_is_reported_by_its_status() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let launcher = fx.root.join("scripts/tool.sh");
    let passing = file(&launcher);
    for (word, judged) in [
        ("artifact-rows", "archives_sha256 of the artifact reference"),
        ("provisioned-apart", "name of the lane's inputs"),
    ] {
        fx.write("evidence/guest/earlier", "an earlier attempt\n");
        for code in [126, 127] {
            let refusal = format!(
                "[ \"$1 ${{2-}}\" != 'lane-read {word}' ] || {{ echo 'tool.sh: refused' >&2; exit {code}; }}\nexec "
            );
            replaced(&launcher, passing.replacen("exec ", &refusal, 1).as_bytes());
            fx.write("evidence/run.txt", "an earlier attempt\n");
            let (lane, _) = attempt(&fx, &env, 1);
            assert_eq!(lane.code, Some(1), "{word} {code}: {lane:?}");
            assert_eq!(
                fx.lane.read("evidence/failure.txt"),
                format!("lane-read {word} ended with status {code} and judged no {judged}\n"),
                "{word} {code}"
            );
            assert!(
                !fx.lane.path("evidence/run.txt").try_exists().unwrap(),
                "{word} {code}: run.txt of an earlier attempt stands"
            );
            assert_eq!(
                fx.lane.path("evidence/guest/earlier").try_exists().unwrap(),
                word == "provisioned-apart",
                "{word} {code}: the earlier guest output"
            );
            assert!(
                !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
                "{word} {code}: the failure came before any build"
            );
            assert_eq!(private_copies(&fx), [] as [&str; 0], "{word} {code}");
        }
    }
}

#[test]
fn a_refused_guest_binder_start_leaves_no_record_of_an_earlier_attempt() {
    let fx = Fixture::new();
    let (env, _, _) = setup(&fx, Case::Pass);
    let launcher = fx.root.join("scripts/tool.sh");
    let passing = file(&launcher);
    let exit = fx.lane.path("evidence/exit.txt");
    let failure = "the guest-binder tool did not build for the guest run; see guest.txt";
    for code in [126, 127] {
        let (lane, _) = attempt(&fx, &env, 0);
        success(&lane);
        std::fs::write(&exit, "124\n").expect("the earlier attempt's exit is written");
        fx.credit("qemu", 1, &env);
        let seeded = parsed(&fx.lane.read("evidence/receipt.json"));
        assert_eq!(string(&seeded, "completion"), "timeout", "{code}");
        assert_eq!(number(&seeded, "executions"), 1, "{code}");
        assert_ne!(member(&seeded, "guest"), &Value::Null, "{code}");

        let refusal = format!(
            "[ \"$1\" != guest-binder ] || {{ echo 'tool.sh: refused' >&2; exit {code}; }}\nexec "
        );
        replaced(&launcher, passing.replacen("exec ", &refusal, 1).as_bytes());
        let (lane, _) = attempt(&fx, &env, 1);
        assert_eq!(lane.code, Some(1), "{code}: {lane:?}");
        contains(&fx.lane.read("evidence/failure.txt"), failure);
        contains(&fx.lane.read("evidence/guest.txt"), "tool.sh: refused");
        for record in ["exit.txt", "run.txt", "report.json", "guest.json"] {
            let path = fx.lane.path(&format!("evidence/{record}"));
            assert!(!path.try_exists().unwrap(), "{code}: {record} stands");
        }
        for record in ["selection.json", "qualified.json", "replay.txt"] {
            let path = fx.lane.path(&format!("evidence/{record}"));
            assert!(
                path.try_exists().unwrap(),
                "{code}: this attempt wrote no {record}"
            );
        }
        let receipt = parsed(&fx.lane.read("evidence/receipt.json"));
        assert_eq!(string(&receipt, "completion"), "tool failure", "{code}");
        assert_eq!(string(&receipt, "detail"), failure, "{code}");
        assert_eq!(number(&receipt, "executions"), 0, "{code}");
        assert!(array(member(&receipt, "executed")).is_empty(), "{code}");
        assert_eq!(member(&receipt, "guest"), &Value::Null, "{code}");
        assert_eq!(
            member(member(&receipt, "bounds"), "exit"),
            &Value::Null,
            "{code}"
        );
        replaced(&launcher, passing.as_bytes());
    }
}

#[test]
fn cancelled_qemu_step_leaves_no_process() {
    let fx = Fixture::new();
    fx.native(false, false);
    let measurement = measured(&fx, Case::Cancel);
    let env = guest_inputs(
        &fx,
        Case::Cancel,
        string(member(&measurement, "host"), "accel"),
    );
    let pins = fx.cancel("qemu", &env);
    contains(&pins, "- RUSTFLAGS=-Ctarget-cpu=x86-64-v2");
}
