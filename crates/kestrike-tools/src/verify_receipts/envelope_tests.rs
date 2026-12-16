//! Each case plants the envelope, the guest record or the console a rule refuses beside the honest
//! one, so a rule that stopped refusing fails here.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::envelope::{
    console_gaps, lineage_gaps, namespace_ids, qualification_gaps, required_controls,
};
use crate::guest_binder::CONSOLE_BYTES;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::qualified_envelope::Domain;

const INSTALLS: &str = "crates/spdk-sys/src/generated/installs";

const INVENTORY: &str = r#"{
    "asan": {"required": {"spdk_sys": {"modules": ["shim_tests"], "tests": ["shim_tests::control"]}}},
    "qemu": {"target": "kestrike", "tests": ["bind::guest"], "member_drain_seconds": 10,
             "namespace_cases": [{"id": "ns::one", "deadline_seconds": 30}]}
}"#;

const ASAN: &str = r#"{
    "ci": {"GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"},
    "executed": ["shim_tests::control"],
    "bounds": {"targets": {"spdk_sys": {"witnesses": {"executed_modules": {"shim_tests": 1}}}}},
    "qualified": {
        "domain": "asan", "attempt": "1", "run": "7", "target": "x86_64-unknown-linux-gnu",
        "rustflags": "-Zsanitizer=address", "sanitizer": "address",
        "install": "crates/spdk-sys/src/generated/installs/native",
        "generated": "outputs/0", "header_digest": "1", "generator_digest": "2",
        "generator": "bindgen",
        "native": {"compilers": "GCC", "configure": "3", "archives": "4", "lineage": "unrecorded"},
        "runtime": {"archive": "rt.a", "sha256": "5", "rustc": "rustc", "llvm": "22"},
        "deadlines": {"build_minutes": 15, "run_minutes": 20, "build_factor": 4, "run_factor": 10},
        "measured": {"domain": "asan", "date": "2026-10-16", "host": "stub", "build_seconds": 175,
                     "run_seconds": 61, "build_peak_rss_mib": 3468, "peak_rss_mib": 8815,
                     "cpus": 4, "memory_mib": 12288}
    }
}"#;

const QEMU: &str = r#"{
    "ci": {"GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"},
    "executed": ["bind::guest"],
    "qualified": {
        "domain": "qemu", "attempt": "1", "run": "7", "target": "x86_64-unknown-linux-gnu",
        "rustflags": "-Ctarget-cpu=x86-64-v2",
        "install": "crates/spdk-sys/src/generated/installs/native",
        "generated": "outputs/0", "header_digest": "1", "generator_digest": "2",
        "generator": "bindgen",
        "native": {"compilers": "GCC", "configure": "3", "archives": "4", "lineage": "unrecorded"},
        "artifact": {"target": "t", "rustflags": "f", "generated": "g", "header_digest": "1",
                     "generator_digest": "2", "archives": "4", "install": "/opt/spdk", "source": "s"},
        "guest": {"cpus": 2, "memory_mib": 2048, "backing_mib": 64},
        "host": {"kernel": "6.12.0", "machine": "x86_64", "runner": "heavy-1", "accel": "kvm"},
        "inputs": {"path": "/etc/guest.env", "sha256": "6"},
        "executable": {"path": "/cache/kestrike", "sha256": "8"},
        "initrd": {"path": "evidence/initrd.img", "sha256": "7"},
        "deadlines": {"handshake_minutes": 5, "run_minutes": 15, "handshake_factor": 4,
                      "run_factor": 10},
        "measured": {"domain": "qemu", "handshake_seconds": 40, "run_seconds": 30,
                     "build_peak_rss_mib": 3500, "peak_rss_mib": 3000, "cpus": 4,
                     "memory_mib": 12288, "date": "2026-10-16",
                     "guest": {"cpus": 2, "memory_mib": 2048, "backing_mib": 64},
                     "host": {"machine": "x86_64", "runners": ["heavy-1", "heavy-2"],
                              "accel": "kvm"}}
    },
    "guest": {
        "outcome": "qualified pass", "reason": null, "run_id": "7", "run_attempt": "1",
        "identity": {"volume": "vol-0", "instance": "i-0", "model": "QEMU NVMe Ctrl",
                     "pci": "1b36:0010"},
        "inputs": {"qemu": {"sha256": "7"}, "kernel": {"sha256": "7"}, "initrd": {"sha256": "7"}},
        "qemu_version": "QEMU emulator version 9.2.0",
        "ready": "kernel=6.12.0 modules=vfio-pci,nvme iommu=intel",
        "reports": ["default refused", "controller 0000:00:04.0 pci 1b36:0010 group 3",
                    "substituted file refused", "other block node refused", "holder refused",
                    "claimed", "bound", "released", "namespace tools ready",
                    "namespace ns::one passed"],
        "argv": ["qemu-system-x86_64", "-device", "intel-iommu,intremap=on", "-append",
                 "console=ttyS0 intel_iommu=on"],
        "bounds": {"memory_mib": 2048, "cpus": 2, "backing_mib": 64, "handshake_seconds": 300,
                   "deadline_seconds": 900, "accel": "kvm"},
        "backing": {"bytes": 67108864}, "cleanup": {"backing_removed": true},
        "guest_exit": 0, "qemu_exit": 0, "reports_overflow": false
    }
}"#;

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(members) => members,
        _ => panic!("the case edits an object"),
    }
}

/// `put` sets the member at the dotted `path` of `receipt` to the JSON `value`, or removes it for
/// an empty `value`.
fn put(receipt: &mut Value, path: &str, value: &str) {
    let (holders, name) = path.rsplit_once('.').unwrap_or(("", path));
    let mut at = receipt;
    for holder in holders.split('.').filter(|holder| !holder.is_empty()) {
        at = object(at).get_mut(holder).expect("the path stands");
    }
    if value.is_empty() {
        object(at).remove(name);
    } else {
        object(at).insert(name, parsed(value));
    }
}

fn planted(honest: &str, edits: &[(&str, &str)]) -> Value {
    let mut receipt = parsed(honest);
    for (path, value) in edits {
        put(&mut receipt, path, value);
    }
    receipt
}

/// `top` creates a checkout root whose `native` install record gives it the lineage identity
/// `unrecorded`.
fn top(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    let installs = scratch.0.join(INSTALLS);
    fs::create_dir_all(&installs).unwrap();
    fs::write(
        installs.join("native"),
        "Target: x86_64-unknown-linux-gnu\n",
    )
    .unwrap();
    scratch
}

fn refusals(domain: Domain, receipt: &Value, top: &Path) -> Vec<(String, String)> {
    qualification_gaps(domain, receipt, &parsed(INVENTORY), top)
        .expect("the receipt and the inventory are read")
        .into_iter()
        .map(|(code, reason)| (code.to_owned(), reason.to_string()))
        .collect()
}

fn unqualified(reason: &str) -> Vec<(String, String)> {
    vec![("unqualified".to_owned(), reason.to_owned())]
}

type Edits<'a> = &'a [(&'a str, &'a str)];

#[test]
fn an_asan_envelope_off_its_rules_leaves_the_receipt_unqualified() {
    let top = top("envelope-asan");
    let gaps = |edits: Edits<'_>| refusals(Domain::Asan, &planted(ASAN, edits), &top.0);
    assert_eq!(gaps(&[]), []);
    let none = "the receipt carries no qualified envelope; the lane wrote no readable \
                qualified.json";
    let stale = format!(
        "the envelope's lineage 0000 is not unrecorded, the identity of the committed \
         {INSTALLS}/native; the record is stale"
    );
    let cases: [(Edits<'_>, &str); 15] = [
        (&[("qualified", "")], none),
        (&[("qualified", "[]")], none),
        (
            &[("qualified.domain", r#""qemu""#)],
            "the envelope names domain 'qemu', expected 'asan'",
        ),
        (
            &[("qualified.attempt", r#""2""#)],
            "the envelope names attempt '2', the run is attempt '1'",
        ),
        (&[("qualified.run", "")], "the envelope names no run"),
        (
            &[("qualified.run", "8")],
            "the envelope names run 8, the receipt is of run '7'",
        ),
        (
            &[("qualified.sanitizer", r#""thread""#)],
            "the envelope names sanitizer 'thread', expected 'address'",
        ),
        (
            &[("qualified.runtime.llvm", r#""""#)],
            "the envelope's runtime lacks ['llvm']",
        ),
        (
            &[("qualified.runtime", r#""rt""#)],
            "the envelope's runtime lacks ['archive', 'sha256', 'rustc', 'llvm']",
        ),
        (
            &[
                ("qualified.target", r#""""#),
                ("qualified.generator", "null"),
            ],
            "the envelope lacks ['target', 'generator']",
        ),
        (
            &[("qualified.deadlines.run_minutes", "10")],
            "the run deadline 10m is below 10 times the measured 61 s (11m)",
        ),
        (
            &[("qualified.measured.domain", r#""qemu""#)],
            "the measurement is of domain 'qemu', expected 'asan'",
        ),
        (&[("qualified.native.lineage", r#""0000""#)], &stale),
        (
            &[("qualified.install", r#""outside""#)],
            "the envelope names install 'outside', no committed record under \
             crates/spdk-sys/src/generated/installs",
        ),
        (
            &[(
                "bounds.targets.spdk_sys.witnesses.executed_modules.shim_tests",
                "0",
            )],
            "spdk_sys attributes no executed test to the required modules ['shim_tests']",
        ),
    ];
    for (edits, reason) in cases {
        assert_eq!(gaps(edits), unqualified(reason), "{edits:?}");
    }
    let unrun = "the spdk_sys control shim_tests::control has no ok outcome";
    assert_eq!(
        gaps(&[("executed", "[]")]),
        [("missing-result".to_owned(), unrun.to_owned())]
    );
    assert_eq!(gaps(&[("ci", "0")]), []);

    // A required test and an executed name that are numbers compare as Python's numbers do.
    let numbered = INVENTORY.replace(r#"["shim_tests::control"]"#, "[7]");
    let counted = |executed: &str| {
        let receipt = planted(ASAN, &[("executed", executed)]);
        let gaps = qualification_gaps(Domain::Asan, &receipt, &parsed(&numbered), &top.0);
        gaps.expect("the receipt is read").len()
    };
    assert_eq!((counted("[7.0]"), counted("[8]")), (0, 1));
}

#[test]
fn a_lineage_is_the_identity_of_a_committed_record_directly_under_the_installs() {
    let top = top("lineage");
    let installs = top.0.join(INSTALLS);
    // A lone carriage return ends a line, so `Source: ` opens one.
    let recorded = "Target: t\rSource: SPDK a DPDK b\nPatches: p\n";
    fs::write(installs.join("built"), recorded).unwrap();
    let digest = python::hexdigest(recorded.as_bytes());
    fs::write(top.0.join("outside"), "Target: t\n").unwrap();
    symlink(top.0.join("outside"), installs.join("linked")).unwrap();
    let gaps = |root: &Path, install: &str, lineage: &str| -> Vec<String> {
        let envelope = format!(r#"{{"install": {install}, "native": {{"lineage": {lineage}}}}}"#);
        let Value::Object(envelope) = parsed(&envelope) else {
            panic!("the envelope is an object");
        };
        let gaps = lineage_gaps(&envelope, root).expect("the record is read");
        gaps.iter().map(ToString::to_string).collect()
    };
    let none: [&str; 0] = [];
    let quoted = |name: &str| format!(r#""{INSTALLS}/{name}""#);
    assert_eq!(gaps(&top.0, &quoted("native"), r#""unrecorded""#), none);
    assert_eq!(
        gaps(&top.0, &quoted("built"), &format!(r#""{digest}""#)),
        none
    );
    let whole = format!(r#""{}""#, installs.join("built").display());
    assert_eq!(gaps(&top.0, &whole, &format!(r#""{digest}""#)), none);
    for measurement in ["Build inputs", "Compilers", "Configure", "Archive"] {
        let recorded = format!("Target: t\nSource: SPDK a DPDK b\n{measurement}: m\n");
        fs::write(installs.join("measured"), &recorded).unwrap();
        let gap = format!(
            "the committed {INSTALLS}/measured holds a line that starts with {measurement}, which \
             measures one build; a record's lineage holds Source and Patches alone"
        );
        let digest = python::hexdigest(recorded.as_bytes());
        for lineage in [r#""unrecorded""#.to_owned(), format!(r#""{digest}""#)] {
            assert_eq!(
                gaps(&top.0, &quoted("measured"), &lineage),
                std::slice::from_ref(&gap),
                "{measurement} {lineage}"
            );
        }
    }
    for (lines, held) in [
        ("Patches: p\n", "0 lines that start with Source"),
        ("Source: SPDK a DPDK b\n", "0 lines that start with Patches"),
        (
            "Source: SPDK a DPDK b\nPatches: p\nPatches: p\n",
            "2 lines that start with Patches",
        ),
        (
            "Source: SPDK a DPDK b\rSource: SPDK a DPDK b\nPatches: p\n",
            "2 lines that start with Source",
        ),
        (
            "Source: \nPatches: p\n",
            "a Source line that names no value",
        ),
        (
            "Source: SPDK a DPDK b\nPatches: unrecorded\n",
            "a Patches line that names no value",
        ),
        (
            "Source: SPDK a DPDK b\nPatches: stale\n",
            "a Patches line that names no value",
        ),
    ] {
        let partial = format!("Target: t\n{lines}");
        fs::write(installs.join("partial"), &partial).unwrap();
        let gap = format!(
            "the committed {INSTALLS}/partial holds {held}; a record's lineage holds Source and \
             Patches once each"
        );
        let identity = format!(r#""{}""#, python::hexdigest(partial.as_bytes()));
        for lineage in [r#""unrecorded""#.to_owned(), identity] {
            assert_eq!(
                gaps(&top.0, &quoted("partial"), &lineage),
                std::slice::from_ref(&gap),
                "{lines:?} {lineage}"
            );
        }
    }
    fs::write(
        installs.join("noted"),
        "Target: t\nNote: Source: SPDK a DPDK b\n",
    )
    .unwrap();
    assert_eq!(gaps(&top.0, &quoted("noted"), r#""unrecorded""#), none);
    assert_eq!(
        gaps(&top.0, &quoted("built"), r#""unrecorded""#),
        [format!(
            "the envelope's lineage unrecorded is not {digest}, the identity of the committed \
             {INSTALLS}/built; the record is stale"
        )]
    );
    let stray = |install: &str| {
        let shown = python::repr(&parsed(install));
        [format!(
            "the envelope names install {shown}, no committed record under {INSTALLS}"
        )]
    };
    for install in [
        r#""outside""#.to_owned(),
        quoted("linked"),
        quoted("absent"),
        quoted("../installs"),
        "7".to_owned(),
    ] {
        assert_eq!(
            gaps(&top.0, &install, r#""unrecorded""#),
            stray(&install),
            "{install}"
        );
    }
    assert_eq!(gaps(&top.0, r#""outside""#, "null"), none);

    let moved = Scratch::new("lineage-moved");
    let generated = moved.0.join(INSTALLS).parent().unwrap().to_owned();
    fs::create_dir_all(&generated).unwrap();
    symlink(&installs, moved.0.join(INSTALLS)).unwrap();
    assert_eq!(
        gaps(&moved.0, &quoted("native"), r#""unrecorded""#),
        stray(&quoted("native"))
    );
}

/// The allocation bound distinguishes counting repeated `Source: ` lines from storing a slice for each.
/// The `Sourcf: ` padding holds record size constant while the `Source: ` count varies.
#[test]
fn a_repeated_lineage_line_is_counted_without_a_list_of_the_record_s_lines() {
    const LINES: usize = 100_000;
    let top = top("lineage-repeated");
    let installs = top.0.join(INSTALLS);
    let twice = format!(
        "Target: t\n{}{}",
        "Source: x\n".repeat(2),
        "Sourcf: x\n".repeat(LINES - 2)
    );
    fs::write(installs.join("twice"), twice).unwrap();
    let repeated = format!("Target: t\n{}", "Source: x\n".repeat(LINES));
    fs::write(installs.join("often"), repeated).unwrap();
    let asked = |name: &str, lines: usize| {
        let envelope =
            format!(r#"{{"install": "{INSTALLS}/{name}", "native": {{"lineage": "unrecorded"}}}}"#);
        let Value::Object(envelope) = parsed(&envelope) else {
            panic!("the envelope is an object");
        };
        let (gaps, bytes) = crate::heap::asked(|| lineage_gaps(&envelope, &top.0));
        let gaps: Vec<String> = gaps
            .expect("the record is read")
            .iter()
            .map(ToString::to_string)
            .collect();
        let gap = format!(
            "the committed {INSTALLS}/{name} holds {lines} lines that start with Source; a record's \
             lineage holds Source and Patches once each"
        );
        assert_eq!(gaps, [gap]);
        bytes
    };
    let (twice, often) = (asked("twice", 2), asked("often", LINES));
    assert!(
        often < twice + LINES,
        "the count of {LINES} lines requested {often} bytes and the count of two {twice}"
    );
}

#[test]
fn a_guest_record_off_its_rules_leaves_the_qemu_receipt_unqualified() {
    let top = top("envelope-qemu");
    let gaps =
        |honest: &str, edits: Edits<'_>| refusals(Domain::Qemu, &planted(honest, edits), &top.0);
    assert_eq!(gaps(QEMU, &[]), []);
    let cases: [(Edits<'_>, &str); 21] = [
        (
            &[("guest", "")],
            "the receipt carries no guest record; the harness wrote no guest.json",
        ),
        (
            &[
                ("guest.outcome", r#""timeout""#),
                ("guest.reason", r#""no handshake""#),
            ],
            "the guest run ended 'timeout': no handshake",
        ),
        (
            &[("guest.qemu_exit", "true")],
            "the guest record's QEMU exit is True, not the integer 0",
        ),
        (
            &[("ci", "{}")],
            "the guest run has no CI run ID and attempt; the guest domain credits a CI run alone",
        ),
        (
            &[("guest.run_id", r#""8""#)],
            "the guest record names run '8', the receipt is of run '7'",
        ),
        (
            &[("guest.run_attempt", "2")],
            "the guest record names attempt 2, the run is attempt '1'",
        ),
        (
            &[("guest.inputs.initrd.sha256", r#""9""#)],
            "the guest ran initrd '9', not the one the lane built at this revision ('7')",
        ),
        (
            &[("guest.ready", r#""kernel=6.12.0 modules= iommu=intel""#)],
            "the guest's ready facts state no ['modules']",
        ),
        (
            &[("guest.reports_overflow", "true")],
            "the guest report count exceeded its bound",
        ),
        (
            &[("guest.reports_overflow", "0")],
            "the guest record states no report overflow flag: 0",
        ),
        (
            &[("guest.console_truncated", "true")],
            "the guest console passed its log's bound",
        ),
        (
            &[("guest.identity.pci", r#""""#)],
            "the guest identity lacks ['pci']",
        ),
        (
            &[("guest.inputs.kernel", "{}")],
            "the guest inputs ['kernel'] carry no digest",
        ),
        (
            &[("guest.qemu_version", "")],
            "the guest record lacks qemu_version",
        ),
        (
            &[("guest.argv", r#"["qemu", "intel_iommu=on"]"#)],
            "the guest ran without the IOMMU settings (an intel-iommu device and intel_iommu=on)",
        ),
        (
            &[("guest.bounds.cpus", "4")],
            "guest cpus 4 differs from measured 2",
        ),
        (
            &[("guest.bounds.deadline_seconds", "0")],
            "the guest bounds lack ['deadline_seconds']",
        ),
        (
            &[("guest.bounds.accel", r#""tcg""#)],
            "the guest ran under accelerator 'tcg', the envelope names 'kvm'",
        ),
        (
            &[("guest.cleanup.backing_removed", "false")],
            "the guest backing is unrecorded or was left behind",
        ),
        (
            &[("qualified.host.runner", r#""other""#)],
            "the measurement was taken on runners ['heavy-1', 'heavy-2'], this run is on 'other'",
        ),
        (
            &[("qualified.deadlines.run_minutes", "5")],
            "the run deadline 5m is below 10 times the measured 30 s plus the namespace \
             members' 40 s (6m)",
        ),
    ];
    for (edits, reason) in cases {
        assert_eq!(gaps(QEMU, edits), unqualified(reason), "{edits:?}");
    }
    let swapped = QEMU.replace(r#""claimed", "bound""#, r#""bound", "claimed""#);
    let [(code, reason)] = &gaps(&swapped, &[])[..] else {
        panic!("a swapped witness order is one gap");
    };
    assert_eq!(code, "unqualified");
    assert!(
        reason.starts_with("the guest reports ['default refused', ")
            && reason.ends_with(
                " lack the ordered witnesses ['default refused', 'substituted file refused', \
                 'other block node refused', 'holder refused', 'claimed', 'bound', 'released']"
            ),
        "{reason}"
    );
    assert_eq!(
        gaps(&QEMU.replace("namespace ns::one passed", "padding"), &[]),
        unqualified(
            "namespace witnesses differ: expected ['namespace tools ready', \
             'namespace ns::one passed'], got ['namespace tools ready']"
        )
    );
    assert_eq!(
        gaps(&QEMU.replace(" group 3", ""), &[]),
        unqualified("the guest reports name no controller with its IOMMU group")
    );
    let unrun = "the kestrike control bind::guest has no ok outcome";
    assert_eq!(
        gaps(QEMU, &[("executed", "[]")]),
        [("missing-result".to_owned(), unrun.to_owned())]
    );
}

const HEADER: &str = "     Running unittests src/lib.rs (guest/kestrike-0123456789abcdef)\n";
const PASSED: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; \
                      finished in 0.10s\n";
const READY: &str = "kernel=6.12.0 modules=vfio-pci,nvme iommu=intel";

/// `console` is a guest run's log: the Cargo header line, the handshake of `ready`, the case's
/// line followed by `reports` in order, `ok`, `summary`, and one `guest-binder: exit` line per
/// entry in `exits`.
fn console(ready: &str, reports: &[String], summary: &str, exits: &[&str]) -> String {
    let mut log = format!("{HEADER}[    0.000000] Linux version 6.12.0\n");
    log.push_str(&format!(
        "guest-binder: ready {ready}\nrunning 1 test\ntest bind::guest ... "
    ));
    for report in reports {
        log.push_str(&format!("guest-binder: {report}\n"));
    }
    log.push_str(&format!("ok\n\n{summary}"));
    for exit in exits {
        log.push_str(&format!("guest-binder: exit {exit}\n"));
    }
    log
}

fn recorded_reports() -> Vec<String> {
    let mut receipt = parsed(QEMU);
    let guest = object(&mut receipt)
        .get_mut("guest")
        .expect("the guest record");
    let Some(Value::Array(reports)) = object(guest).get("reports") else {
        panic!("the guest record holds its reports");
    };
    reports
        .iter()
        .map(|report| python::str_of(report).to_string())
        .collect()
}

fn console_of(log: Option<&str>, edits: Edits<'_>) -> Vec<String> {
    let scratch = Scratch::new("console");
    if let Some(log) = log {
        fs::write(scratch.0.join("run.txt"), log).unwrap();
    }
    let ids = namespace_ids(&parsed(INVENTORY)).expect("the inventory names its members");
    console_gaps(&planted(QEMU, edits), &scratch.0, &ids)
        .expect("the console is read")
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_console_other_than_the_guest_record_leaves_gaps() {
    let reports = recorded_reports();
    let honest = console(READY, &reports, PASSED, &["0"]);
    let none: [&str; 0] = [];
    assert_eq!(console_of(Some(&honest), &[]), none);
    assert_eq!(console_of(Some(&honest.replace('\n', "\r\n")), &[]), none);
    // Cargo owns the first line, so guest exit parsing starts on the second line.
    let headed = honest.replacen(HEADER, "guest-binder: exit 1\n", 1);
    assert_eq!(console_of(Some(&headed), &[]), none);

    let differ = "the console's reports differ from the guest record";
    let mut longer = reports.clone();
    longer.push("padding".to_owned());
    assert_eq!(
        console_of(Some(&console(READY, &longer, PASSED, &["0"])), &[]),
        [differ]
    );
    longer.extend((0..256).map(|at| format!("padding {at}")));
    assert_eq!(
        console_of(Some(&console(READY, &longer, PASSED, &["0"])), &[]),
        ["the report count exceeded its bound of 256", differ]
    );
    assert_eq!(
        console_of(
            Some(&console("kernel=other", &reports, PASSED, &["0"])),
            &[]
        ),
        ["the console's handshake 'kernel=other' differs from the guest record's ready facts"]
    );
    for (exits, shown) in [
        (&["1"][..], "1"),
        (&["0", "0"], "None"),
        (&["0000"], "None"),
        (&[], "None"),
    ] {
        assert_eq!(
            console_of(Some(&console(READY, &reports, PASSED, exits)), &[]),
            [format!("the guest reports exit {shown}, not one exit 0")],
            "{exits:?}"
        );
    }
    for exit in ["true", "0.0", "1", ""] {
        assert_eq!(
            console_of(Some(&honest), &[("guest.guest_exit", exit)]),
            ["the guest record's exit differs from the console's"],
            "{exit}"
        );
    }
    assert_eq!(
        console_of(Some(&honest), &[("guest.reports", "")]),
        [differ]
    );

    // The bound counts the characters behind the Cargo line: one short of it leaves no gap, and
    // a two-byte character counts once.
    let room = CONSOLE_BYTES - (honest.len() - HEADER.len());
    let bounded = "the log reached its bound of 67108864 characters";
    let padded = |pad: &str, count: usize| format!("{honest}{}", pad.repeat(count));
    assert_eq!(console_of(Some(&padded("x", room - 1)), &[]), none);
    assert_eq!(console_of(Some(&padded("\u{e9}", room - 1)), &[]), none);
    assert_eq!(console_of(Some(&padded("x", room)), &[]), [bounded]);

    let failed = PASSED.replace("ok. 1 passed; 0 failed", "FAILED. 0 passed; 1 failed");
    assert_eq!(
        console_of(Some(&console(READY, &reports, &failed, &["0"])), &[]),
        [format!(
            "the guest's test summary ['running 1 test', '{}'] is not one passing test",
            failed.trim_end()
        )]
    );
    assert_eq!(
        console_of(None, &[]),
        [
            "namespace witnesses differ: expected ['namespace tools ready', \
             'namespace ns::one passed'], got []",
            differ,
            "the console's handshake None differs from the guest record's ready facts",
            "the guest reports exit None, not one exit 0",
            "the guest's test summary [] is not one passing test",
        ]
    );
}

#[test]
fn a_linked_console_and_a_member_of_another_kind_are_faults() {
    let scratch = Scratch::new("console-linked");
    fs::write(scratch.0.join("real.txt"), "").unwrap();
    symlink("real.txt", scratch.0.join("run.txt")).unwrap();
    let ids = namespace_ids(&parsed(INVENTORY)).unwrap();
    assert!(console_gaps(&parsed(QEMU), &scratch.0, &ids).is_err());
    fs::remove_file(scratch.0.join("run.txt")).unwrap();
    fs::write(scratch.0.join("run.txt"), [0xff, b'\n']).unwrap();
    let undecoded = console_gaps(&parsed(QEMU), &scratch.0, &ids).unwrap_err();
    assert_eq!(undecoded.class(), "UnicodeDecodeError");
    assert_eq!(
        namespace_ids(&parsed("{}")).unwrap_err().class(),
        "KeyError"
    );
    let numbered = namespace_ids(&parsed(r#"{"qemu": 7}"#)).unwrap_err();
    assert_eq!(numbered.class(), "TypeError");

    let top = top("envelope-faults");
    let class = |domain: Domain, receipt: &Value, inventory: &str| {
        qualification_gaps(domain, receipt, &parsed(inventory), &top.0)
            .unwrap_err()
            .class()
    };
    assert_eq!(
        class(Domain::Asan, &parsed("[]"), INVENTORY),
        "AttributeError"
    );
    let listed = planted(ASAN, &[("ci", "[1]")]);
    assert_eq!(class(Domain::Asan, &listed, INVENTORY), "AttributeError");
    let counted = planted(ASAN, &[("executed", "7")]);
    assert_eq!(class(Domain::Asan, &counted, INVENTORY), "TypeError");
    assert_eq!(class(Domain::Asan, &parsed(ASAN), "{}"), "KeyError");
    assert_eq!(
        class(Domain::Qemu, &parsed(QEMU), r#"{"asan": {}}"#),
        "KeyError"
    );
    let numbered = planted(QEMU, &[("guest.reports", "7")]);
    assert_eq!(class(Domain::Qemu, &numbered, INVENTORY), "TypeError");
}

#[test]
fn required_controls_come_in_the_order_of_their_targets_names() {
    let inventory = parsed(
        r#"{"asan": {"required": {"b": {"tests": ["b::one"]}, "a": {"tests": ["a::one"]}}}}"#,
    );
    let controls = required_controls(Domain::Asan, &inventory).unwrap();
    let shown: Vec<(String, String)> = controls
        .iter()
        .map(|(target, tests)| (target.to_string(), json::line(tests)))
        .collect();
    assert_eq!(
        shown,
        [
            ("a".to_owned(), r#"["a::one"]"#.to_owned()),
            ("b".to_owned(), r#"["b::one"]"#.to_owned())
        ]
    );
}
