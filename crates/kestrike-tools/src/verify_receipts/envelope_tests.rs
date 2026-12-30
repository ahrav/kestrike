//! Each case plants the envelope, the guest record or the console a rule refuses beside the honest
//! one, so a rule that stopped refusing fails here.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::envelope::{
    Calls, console_gaps, console_gaps_with, evidence_text, lineage_gaps, lineage_gaps_with,
    namespace_ids, qualification_gaps, required_controls, unprotected,
};
use super::fault::Fault;
use crate::guest_binder::{CONSOLE_BYTES, console_lines};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::{Scratch, in_directory};
use crate::python;
use crate::qualified_envelope::Domain;
use crate::verify_receipts::starts::REJUDGE;

const INSTALLS: &str = "crates/spdk-sys/src/generated/installs";

const INVENTORY: &str = r#"{
    "asan": {"required": {"spdk_sys": {"modules": ["shim_tests"], "tests": ["shim_tests::control"]}}},
    "qemu": {"target": "kestrike", "tests": ["bind::guest"], "member_drain_seconds": 10,
             "namespace_cases": [{"id": "ns::one", "deadline_seconds": 30}]}
}"#;

pub(super) const ASAN: &str = r#"{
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

pub(super) const QEMU: &str = r#"{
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
pub(super) fn top(name: &str) -> Scratch {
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

/// An envelope's `native.archives_sha256` equals the SHA-256 the receipt binds for
/// `native-archive-rows.txt`, or the receipt is unqualified.
#[test]
fn an_envelope_s_archives_sha256_is_held_to_the_archive_rows_the_receipt_binds() {
    let top = top("envelope-rows");
    let rows = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
    let rebuilt = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
    let member = "qualified.native.archives_sha256";
    let quoted = |digest: &str| format!("\"{digest}\"");
    let bound = |digest: &str| format!(r#"{{"native-archive-rows.txt": {digest}}}"#);
    let tool = pinned(rows);
    for (domain, honest) in [(Domain::Asan, ASAN), (Domain::Qemu, QEMU)] {
        let gaps = |edits: Edits<'_>| {
            let mut receipt = planted(honest, edits);
            if domain == Domain::Qemu {
                put(&mut receipt, "tool", &tool);
            }
            refusals(domain, &receipt, &top.0)
        };
        let named = quoted(rows);
        assert_eq!(
            gaps(&[(member, &named), ("inputs", &bound(&named))]),
            [],
            "{domain:?}"
        );
        assert_eq!(
            gaps(&[(member, &named), ("inputs", &bound(&quoted(rebuilt)))]),
            unqualified(&format!(
                "the envelope's archives_sha256 {rows} is not {rebuilt}, the SHA-256 of the \
                 native-archive-rows.txt the receipt binds"
            )),
            "{domain:?}"
        );
        assert_eq!(
            gaps(&[(member, &named), ("inputs", &bound("null"))]),
            unqualified(&format!(
                "the envelope's archives_sha256 {rows} is not None, the SHA-256 of the \
                 native-archive-rows.txt the receipt binds"
            )),
            "{domain:?}"
        );
        let unbound = format!(
            "the envelope names archives_sha256 {rows}, and the receipt binds no digest of \
             native-archive-rows.txt"
        );
        assert_eq!(gaps(&[(member, &named)]), unqualified(&unbound));
        assert_eq!(
            gaps(&[(member, &named), ("inputs", "7")]),
            unqualified(&unbound)
        );
        let upper = rows.to_uppercase();
        for (value, shown) in [
            ("null".to_owned(), "None".to_owned()),
            ("7".to_owned(), "7".to_owned()),
            (quoted(""), "''".to_owned()),
            (quoted(&rows[1..]), format!("'{}'", &rows[1..])),
            (quoted(&upper), format!("'{upper}'")),
        ] {
            assert_eq!(
                gaps(&[(member, &value), ("inputs", &bound(&value))]),
                unqualified(&format!(
                    "the envelope's archives_sha256 {shown} is no SHA-256 digest"
                )),
                "{domain:?}"
            );
        }
    }
}

fn pinned(digest: &str) -> String {
    format!(
        r#"{{"provenance": ["- rustc", "- artifact reference archives_sha256 {digest}: the SHA-256 of its install's archive rows"]}}"#
    )
}

/// Qualifying a QEMU receipt whose envelope names `native.archives_sha256` requires a
/// `tool.provenance` array that holds the artifact-reference line for that digest.
#[test]
fn a_qemu_envelope_s_archives_sha256_is_held_to_the_lane_s_line_in_the_provenance() {
    let top = top("envelope-pinned");
    let rows = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
    let rebuilt = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
    let named = format!("\"{rows}\"");
    let inputs = format!(r#"{{"native-archive-rows.txt": {named}}}"#);
    let qemu = |tool: &str| {
        let edits = [
            ("qualified.native.archives_sha256", named.as_str()),
            ("inputs", inputs.as_str()),
            ("tool", tool),
        ];
        refusals(Domain::Qemu, &planted(QEMU, &edits), &top.0)
    };
    assert_eq!(qemu(&pinned(rows)), []);
    let unpinned = unqualified(&format!(
        "the envelope names archives_sha256 {rows}, and no line of the receipt's \
         tool.provenance states it as the artifact reference's"
    ));
    let line = format!(
        "- artifact reference archives_sha256 {rows}: the SHA-256 of its install's archive rows"
    );
    let unprotected = "- artifact reference holds no archives_sha256: unprotected, an archive of \
                       its install outside native-archives.txt can change under it";
    for tool in [
        String::new(),
        "7".to_owned(),
        r#"{"provenance": ["- rustc"]}"#.to_owned(),
        format!(r#"{{"provenance": "{line}"}}"#),
        format!(r#"{{"provenance": ["{line} "]}}"#),
        format!(r#"{{"provenance": ["{unprotected}"]}}"#),
        pinned(rebuilt),
    ] {
        assert_eq!(qemu(&tool), unpinned, "{tool}");
    }
    for repeated in [&line, unprotected] {
        let tool = format!(r#"{{"provenance": ["{line}", "{repeated}"]}}"#);
        assert_eq!(
            qemu(&tool),
            unqualified(
                "the receipt's tool.provenance holds 2 lines for the artifact reference's \
                 archives_sha256"
            ),
            "{tool}"
        );
    }
    let asan = planted(
        ASAN,
        &[
            ("qualified.native.archives_sha256", named.as_str()),
            ("inputs", inputs.as_str()),
        ],
    );
    assert_eq!(refusals(Domain::Asan, &asan, &top.0), []);
}

/// An ASan receipt's `tool.provenance` can hold one `- measured archives_sha256` line. The
/// verifier requires the envelope's `native.archives_sha256` to match the archive-rows digest
/// recorded in that line.
#[test]
fn an_asan_envelope_s_archives_sha256_is_held_to_the_lane_s_measured_line_where_one_stands() {
    let top = top("envelope-measured");
    let rows = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
    let rebuilt = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
    let line = |digest: &str| {
        format!("- measured archives_sha256 {digest}: the SHA-256 of the install's archive rows")
    };
    let provenance = |lines: &[String]| {
        let quoted: Vec<String> = lines.iter().map(|line| format!("\"{line}\"")).collect();
        format!(r#"{{"provenance": ["- rustc", {}]}}"#, quoted.join(", "))
    };
    let asan = |digest: Option<&str>, bound: Option<&str>, tool: &str| {
        let named = digest.map(|digest| format!("\"{digest}\""));
        let inputs = bound.map(|bound| format!(r#"{{"native-archive-rows.txt": "{bound}"}}"#));
        let mut edits = vec![("tool", tool)];
        if let Some(named) = &named {
            edits.push(("qualified.native.archives_sha256", named.as_str()));
        }
        if let Some(inputs) = &inputs {
            edits.push(("inputs", inputs.as_str()));
        }
        refusals(Domain::Asan, &planted(ASAN, &edits), &top.0)
    };
    let stated = provenance(&[line(rows)]);
    assert_eq!(asan(Some(rows), Some(rows), &stated), []);
    assert_eq!(
        asan(Some(rows), Some(rows), r#"{"provenance": ["- rustc"]}"#),
        []
    );
    let other = unqualified(&format!(
        "the envelope names archives_sha256 {rebuilt}, and the receipt's tool.provenance states \
         another line for the lane's measured archives_sha256"
    ));
    assert_eq!(asan(Some(rebuilt), Some(rebuilt), &stated), other);
    let spaced = provenance(&[format!("{} ", line(rebuilt))]);
    assert_eq!(asan(Some(rebuilt), Some(rebuilt), &spaced), other);
    for second in [rows, rebuilt] {
        let twice = provenance(&[line(rows), line(second)]);
        assert_eq!(
            asan(Some(rows), Some(rows), &twice),
            unqualified(
                "the receipt's tool.provenance holds 2 lines for the lane's measured \
                 archives_sha256"
            ),
            "{second}"
        );
    }
    assert_eq!(
        asan(None, None, &stated),
        unqualified(
            "the receipt's tool.provenance holds a line for the lane's measured \
             archives_sha256, and the receipt binds no digest of native-archive-rows.txt"
        )
    );
    assert_eq!(
        asan(None, Some(rows), &stated),
        unqualified(
            "the receipt binds native-archive-rows.txt and the envelope holds no \
             native.archives_sha256"
        )
    );
    let named = format!("\"{rows}\"");
    let inputs = format!(r#"{{"native-archive-rows.txt": {named}}}"#);
    let both = provenance(&[
        line(rebuilt),
        format!(
            "- artifact reference archives_sha256 {rows}: the SHA-256 of its install's archive rows"
        ),
    ]);
    let qemu = planted(
        QEMU,
        &[
            ("qualified.native.archives_sha256", named.as_str()),
            ("inputs", inputs.as_str()),
            ("tool", both.as_str()),
        ],
    );
    assert_eq!(refusals(Domain::Qemu, &qemu, &top.0), []);
}

/// The verifier accepts an envelope whose `native` record omits `archives_sha256` and marks the
/// envelope unprotected.
#[test]
fn an_envelope_that_omits_archives_sha256_is_read_and_named_unprotected() {
    let top = top("envelope-unprotected");
    let sentence = "the envelope holds no native.archives_sha256: unprotected, an archive of its \
                    install outside native-archives.txt can change under it";
    let digest = r#""c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1""#;
    for (domain, honest) in [(Domain::Asan, ASAN), (Domain::Qemu, QEMU)] {
        let older = planted(honest, &[]);
        assert_eq!(refusals(domain, &older, &top.0), [], "{domain:?}");
        assert_eq!(unprotected(&older), Some(sentence), "{domain:?}");
        let bound = planted(honest, &[("qualified.native.archives_sha256", digest)]);
        assert_eq!(unprotected(&bound), None, "{domain:?}");
        for edit in ["", "[]", "null"] {
            let bare = planted(honest, &[("qualified", edit)]);
            assert_eq!(unprotected(&bare), None, "{domain:?}: {edit:?}");
        }
        let rows = ("inputs", r#"{"native-archive-rows.txt": "0"}"#);
        let measured = planted(honest, &[rows]);
        assert_eq!(
            refusals(domain, &measured, &top.0),
            unqualified(
                "the receipt binds native-archive-rows.txt and the envelope holds no \
                 native.archives_sha256"
            ),
            "{domain:?}"
        );
        let pin = "- artifact reference holds no archives_sha256: unprotected, an archive of its \
                   install outside native-archives.txt can change under it";
        let tool = format!(r#"{{"provenance": ["- rustc", "{pin}"]}}"#);
        let named = planted(honest, &[rows, ("tool", &tool)]);
        let expected = match domain {
            Domain::Qemu => Vec::new(),
            Domain::Asan => unqualified(
                "the receipt binds native-archive-rows.txt and the envelope holds no \
                 native.archives_sha256",
            ),
        };
        assert_eq!(refusals(domain, &named, &top.0), expected, "{domain:?}");
        let unbound = match domain {
            Domain::Qemu => unqualified(
                "the receipt's tool.provenance holds a line for the artifact reference's \
                 archives_sha256, and the receipt binds no digest of native-archive-rows.txt",
            ),
            Domain::Asan => Vec::new(),
        };
        for tool in [tool.as_str(), &pinned(&digest[1..65])] {
            let stated = planted(honest, &[("tool", tool)]);
            assert_eq!(
                refusals(domain, &stated, &top.0),
                unbound,
                "{domain:?}: {tool}"
            );
        }
    }
    assert_eq!(unprotected(&parsed("[]")), None);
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
    ] {
        assert_eq!(
            gaps(&top.0, &install, r#""unrecorded""#),
            stray(&install),
            "{install}"
        );
    }
    assert_eq!(gaps(&top.0, r#""outside""#, "null"), none);

    // A name that reaches the record through a directory alias is no entry of the installs, and a
    // link beside the record that names it is refused by the read.
    symlink(&installs, top.0.join("alias")).unwrap();
    symlink("built", installs.join("near")).unwrap();
    assert_eq!(
        fs::read(top.0.join("alias/built")).unwrap(),
        recorded.as_bytes()
    );
    assert_eq!(
        fs::read(installs.join("near")).unwrap(),
        recorded.as_bytes()
    );
    assert_eq!(
        gaps(&top.0, r#""alias/built""#, &format!(r#""{digest}""#)),
        stray(r#""alias/built""#)
    );
    let judged = |install: &str, step: &dyn Fn()| {
        let envelope = format!(r#"{{"install": {install}, "native": {{"lineage": "{digest}"}}}}"#);
        let Value::Object(envelope) = parsed(&envelope) else {
            panic!("the envelope is an object");
        };
        let calls = Calls {
            step,
            ..Calls::REAL
        };
        lineage_gaps_with(&envelope, &top.0, &calls).map_err(|fault| fault.to_string())
    };
    // A link that takes the place of the installs between the checks by name and the read is
    // refused by the read, which walks each component from the top level.
    let swapped = Scratch::new("lineage-swapped");
    fs::write(swapped.0.join("built"), recorded).unwrap();
    let swap = || {
        fs::rename(&installs, top.0.join("kept")).unwrap();
        symlink(&swapped.0, &installs).unwrap();
    };
    assert_eq!(
        judged(&quoted("built"), &swap),
        Err(format!(
            "OSError: {}: '{INSTALLS}' is a symbolic link",
            installs.join("built").display()
        ))
    );
    fs::remove_file(&installs).unwrap();
    fs::rename(top.0.join("kept"), &installs).unwrap();
    assert_eq!(judged(&quoted("built"), &|| {}), Ok(Vec::new()));
    assert_eq!(
        judged(&quoted("near"), &|| {}),
        Err(format!(
            "OSError: {}: '{INSTALLS}/near' is a symbolic link",
            installs.join("near").display()
        ))
    );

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

type Judged = Result<Vec<String>, String>;

fn envelope_of(install: Value, lineage: &str) -> Object {
    let mut native = Object::new();
    native.insert("lineage", Value::String(lineage.into()));
    let mut envelope = Object::new();
    envelope.insert("install", install);
    envelope.insert("native", Value::Object(native));
    envelope
}

fn spoken(judged: Result<Vec<Text>, Fault>) -> Judged {
    judged
        .map(|gaps| gaps.iter().map(ToString::to_string).collect())
        .map_err(|fault| fault.to_string())
}

fn system(path: &Path, errno: i32) -> Judged {
    Err(Fault::system(path, &io::Error::from_raw_os_error(errno)).to_string())
}

fn lineage_of(top: &Path, name: &Path, lineage: &str) -> Judged {
    let install = Value::String(Text::from_os(name.as_os_str()));
    spoken(lineage_gaps(&envelope_of(install, lineage), top))
}

fn no_record(name: &Path) -> Judged {
    let shown = python::repr(&Value::String(Text::from_os(name.as_os_str())));
    Ok(vec![format!(
        "the envelope names install {shown}, no committed record under {INSTALLS}"
    )])
}

#[test]
fn a_relative_install_name_is_walked_as_the_envelope_spells_it_below_a_relative_top() {
    let scratch = Scratch::new("lineage-relative");
    let record = |top: &str, name: &str, bytes: &str| {
        let installs = scratch.0.join(top).join(INSTALLS);
        fs::create_dir_all(&installs).unwrap();
        fs::write(installs.join(name), bytes).unwrap();
    };
    let archived = "Target: b\nArchive: b.tar\n";
    record("repo", "a", "Target: a\n");
    record("repo", "b", archived);
    record("crates", "a", "Target: a\n");
    let nested = scratch.0.join("repo/repo").join(INSTALLS);
    fs::create_dir_all(&nested).unwrap();
    symlink(
        scratch.0.join("repo").join(INSTALLS).join("b"),
        nested.join("a"),
    )
    .unwrap();
    symlink("repo", scratch.0.join("link")).unwrap();
    let direct = Path::new(INSTALLS).join("a");
    let prefixed = Path::new("repo").join(&direct);
    let digest = python::hexdigest(archived.as_bytes());

    in_directory(&scratch.0, || {
        let here = std::env::current_dir().unwrap();
        let read: Judged = Ok(Vec::new());
        let mut rows = Vec::new();
        for top in ["repo", "crates", "link"] {
            rows.push((top, direct.clone(), "unrecorded", read.clone()));
        }
        assert_eq!(
            fs::read(Path::new("repo").join(&prefixed)).unwrap(),
            archived.as_bytes()
        );
        for lineage in ["unrecorded", digest.as_str()] {
            rows.push(("repo", prefixed.clone(), lineage, no_record(&prefixed)));
        }
        // An absolute install is `<INSTALLS>/a` below the resolved top, or below the working
        // directory joined to the caller's `top`.
        for (top, ahead) in [("repo", "repo"), ("link", "repo"), ("link", "link")] {
            let name = here.join(ahead).join(&direct);
            rows.push((top, name, "unrecorded", read.clone()));
        }
        let aliased = here.join("link").join(&direct);
        let stray = no_record(&aliased);
        rows.push(("repo", aliased, "unrecorded", stray));
        let found: Vec<Judged> = rows
            .iter()
            .map(|(top, name, lineage, _)| lineage_of(Path::new(top), name, lineage))
            .collect();
        let expected: Vec<Judged> = rows.into_iter().map(|row| row.3).collect();
        assert_eq!(found, expected);
    });
}

#[test]
fn an_absolute_install_name_stands_below_the_resolved_top_or_the_top_as_the_caller_spells_it() {
    let top = top("lineage-absolute");
    let record = |ahead: &Path| ahead.join(INSTALLS).join("native");
    // `link` resolves to the directory that holds `link`, so an install through `link` also
    // begins with the resolved top.
    symlink(".", top.0.join("link")).unwrap();
    symlink(&top.0, top.0.join("alias")).unwrap();
    let through = top.0.join("link");
    let aside = Scratch::new("lineage-aside");
    let beside = aside.0.join("link");
    symlink(&top.0, &beside).unwrap();
    let read: Judged = Ok(Vec::new());
    let rows = [
        (&through, record(&top.0), true),
        (&through, record(&through), true),
        (&through, record(&top.0.join("alias")), false),
        (&through, record(&through.join("link")), false),
        (&beside, record(&beside), true),
        (&beside, record(&top.0), true),
        (&top.0, record(&beside), false),
    ];
    for (_, name, _) in &rows {
        assert_eq!(
            fs::read(name).unwrap(),
            b"Target: x86_64-unknown-linux-gnu\n"
        );
    }
    let found: Vec<Judged> = rows
        .iter()
        .map(|(top, name, _)| lineage_of(top, name, "unrecorded"))
        .collect();
    let expected: Vec<Judged> = rows
        .iter()
        .map(|(_, name, direct)| {
            if *direct {
                read.clone()
            } else {
                no_record(name)
            }
        })
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn an_install_name_off_the_shape_of_a_record_is_a_gap_ahead_of_every_lookup() {
    let scratch = Scratch::new("lineage-shape");
    // `top` is a link to itself. Resolving `top`, or a path that has `top` as a component, fails
    // with `ELOOP`.
    let top = scratch.0.join("loop");
    symlink("loop", &top).unwrap();
    let direct = Path::new(INSTALLS).join("built");
    let longest = Path::new(INSTALLS).join("a".repeat(255));
    for shaped in [direct.clone(), scratch.0.join(&direct), longest] {
        let fault = lineage_of(&top, &shaped, "unrecorded").unwrap_err();
        assert!(fault.starts_with("OSError: symlink loop from "), "{fault}");
    }

    let deep = |count: usize| "a/".repeat(count);
    let within = PathBuf::from(deep(1000)).join("built");
    assert!(within.as_os_str().len() < 4096);
    let names = [
        within,
        Path::new(INSTALLS).join(deep(1 << 20)).join("built"),
        Path::new("/").join(deep(1 << 20)).join(&direct),
        Path::new("/").join(deep(2048)).join(&direct),
        Path::new(INSTALLS).join("deeper/built"),
        Path::new(INSTALLS).join("a".repeat(256)),
        Path::new("/top").join(INSTALLS).join("deeper/built"),
        Path::new("repo").join(&direct),
        Path::new(INSTALLS).join(".."),
        PathBuf::from(INSTALLS),
        PathBuf::from("/"),
        PathBuf::new(),
    ];
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let over: Judged = Ok(vec![format!(
        "the envelope names an install of more than {limit} bytes, no committed record under \
         {INSTALLS}"
    )]);
    let gaps: Vec<(usize, bool)> = names
        .iter()
        .map(|name| {
            let bytes = name.as_os_str().len();
            let gap = if bytes > limit {
                over.clone()
            } else {
                no_record(name)
            };
            (bytes, lineage_of(&top, name, "unrecorded") == gap)
        })
        .collect();
    let expected: Vec<(usize, bool)> = names
        .iter()
        .map(|name| (name.as_os_str().len(), true))
        .collect();
    assert_eq!(gaps, expected);
}

#[test]
fn a_record_whose_status_read_fails_is_a_fault_and_an_absent_record_is_a_gap() {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let top = top("lineage-status");
    let installs = top.0.join(INSTALLS);
    let native = Path::new(INSTALLS).join("native");
    let absent = Path::new(INSTALLS).join("absent");
    fs::set_permissions(&installs, Permissions::from_mode(0o600)).unwrap();
    let unsearched = [&native, &absent].map(|name| lineage_of(&top.0, name, "unrecorded"));
    fs::set_permissions(&installs, Permissions::from_mode(0o700)).unwrap();
    let denied = |name: &Path| system(&top.0.join(name), libc::EACCES);
    assert_eq!(unsearched, [denied(&native), denied(&absent)]);
    assert_eq!(lineage_of(&top.0, &native, "unrecorded"), Ok(Vec::new()));
    assert_eq!(
        lineage_of(&top.0, &absent, "unrecorded"),
        no_record(&absent)
    );
}

#[test]
fn a_failed_status_read_of_a_record_that_opens_is_the_fault_of_that_read() {
    let top = top("lineage-status-call");
    let name = Path::new(INSTALLS).join("native");
    let install = Value::String(Text::from_os(name.as_os_str()));
    let envelope = envelope_of(install, "unrecorded");
    let judged = |status: fn(&Path) -> io::Result<fs::Metadata>| {
        let calls = Calls {
            status,
            ..Calls::REAL
        };
        spoken(lineage_gaps_with(&envelope, &top.0, &calls))
    };
    let record = top.0.join(&name);
    assert_eq!(judged(|record| fs::metadata(record)), Ok(Vec::new()));
    let denied = judged(|_| Err(io::Error::from_raw_os_error(libc::EACCES)));
    assert_eq!(denied, system(&record, libc::EACCES));
    assert!(denied.unwrap_err().starts_with("PermissionError: "));
    assert_eq!(
        judged(|_| Err(io::Error::from_raw_os_error(libc::ENOTDIR))),
        system(&record, libc::ENOTDIR)
    );
    assert_eq!(
        judged(|_| Err(io::Error::from_raw_os_error(libc::ENOENT))),
        no_record(&name)
    );
}

#[test]
fn a_relative_top_is_resolved_from_the_one_read_of_the_working_directory() {
    let scratch = Scratch::new("lineage-one-read");
    let lineage = "Target: b\nSource: s\nPatches: p\n";
    for (side, bytes) in [("first", "Target: a\n"), ("second", lineage)] {
        let installs = scratch.0.join(side).join("repo").join(INSTALLS);
        fs::create_dir_all(&installs).unwrap();
        fs::write(installs.join("built"), bytes).unwrap();
    }
    // The distinct `built` records expose relative lookups that bypass `calls.here`.
    fn second() -> io::Result<PathBuf> {
        let first = std::env::current_dir()?;
        Ok(first
            .parent()
            .expect("the scratch directory")
            .join("second"))
    }
    let direct = Path::new(INSTALLS).join("built");
    let behind = scratch.0.join("second/repo").join(&direct);
    let digest = python::hexdigest(lineage.as_bytes());
    let found = in_directory(&scratch.0.join("first"), || {
        let calls = Calls {
            here: second,
            ..Calls::REAL
        };
        [direct.as_path(), behind.as_path()].map(|name| {
            let install = Value::String(Text::from_os(name.as_os_str()));
            let envelope = envelope_of(install, &digest);
            spoken(lineage_gaps_with(&envelope, Path::new("repo"), &calls))
        })
    });
    assert_eq!(found, [Ok(Vec::new()), Ok(Vec::new())]);
}

#[test]
fn the_status_of_the_named_entry_decides_whether_a_record_is_absent() {
    let top = top("lineage-named");
    let installs = top.0.join(INSTALLS);
    let name = |entry: &str| Path::new(INSTALLS).join(entry);
    fs::write(installs.join("plain"), "Target: p\n").unwrap();
    fs::create_dir(installs.join("deeper")).unwrap();
    symlink("plain/child/../../missing", installs.join("through")).unwrap();
    symlink("plain/child/../../../x", installs.join("outward")).unwrap();
    symlink("nothing", installs.join("dangling")).unwrap();
    // The lookup of `through` fails at the file `plain` with `ENOTDIR`, and the resolver's
    // rewrite of that link is the absent entry `missing`.
    assert_eq!(
        crate::paths::resolve(&installs.join("through")).unwrap(),
        installs.join("missing")
    );
    assert_eq!(
        crate::paths::resolve(&installs.join("outward")).unwrap(),
        installs.parent().unwrap().join("x")
    );
    for link in ["through", "outward"] {
        assert_eq!(
            lineage_of(&top.0, &name(link), "unrecorded"),
            system(&installs.join(link), libc::ENOTDIR),
            "{link}"
        );
    }
    for absent in [name("dangling"), name("missing")] {
        assert_eq!(
            lineage_of(&top.0, &absent, "unrecorded"),
            no_record(&absent)
        );
    }
    let stepped = name("deeper/../native");
    assert_eq!(
        fs::read(top.0.join(&stepped)).unwrap(),
        b"Target: x86_64-unknown-linux-gnu\n"
    );
    assert_eq!(
        lineage_of(&top.0, &stepped, "unrecorded"),
        no_record(&stepped)
    );
}

#[test]
fn an_entry_name_of_255_bytes_is_read_and_one_of_256_bytes_is_a_gap() {
    let top = top("lineage-entry");
    let longest = Path::new(INSTALLS).join("a".repeat(255));
    fs::write(top.0.join(&longest), "Target: t\n").unwrap();
    assert_eq!(lineage_of(&top.0, &longest, "unrecorded"), Ok(Vec::new()));
    let over = Path::new(INSTALLS).join("a".repeat(256));
    assert_eq!(
        fs::metadata(top.0.join(&over)).unwrap_err().raw_os_error(),
        Some(libc::ENAMETOOLONG)
    );
    assert_eq!(lineage_of(&top.0, &over, "unrecorded"), no_record(&over));
}

#[test]
fn a_status_read_through_a_directory_without_search_is_a_fault() {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let top = top("lineage-closed");
    let installs = top.0.join(INSTALLS);
    let closed = installs.join("closed");
    fs::create_dir(&closed).unwrap();
    symlink("closed/../missing", installs.join("behind")).unwrap();
    symlink("closed/sub/../../../x", installs.join("outward")).unwrap();
    assert_eq!(
        crate::paths::resolve(&installs.join("behind")).unwrap(),
        installs.join("missing")
    );
    let names = ["behind", "outward"].map(|link| Path::new(INSTALLS).join(link));
    fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();
    let rewritten = crate::paths::resolve(&installs.join("outward"));
    let found = names
        .each_ref()
        .map(|name| lineage_of(&top.0, name, "unrecorded"));
    fs::set_permissions(&closed, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(rewritten.unwrap(), installs.parent().unwrap().join("x"));
    assert_eq!(
        found,
        ["behind", "outward"].map(|link| system(&installs.join(link), libc::EACCES))
    );
    for name in &names {
        assert_eq!(lineage_of(&top.0, name, "unrecorded"), no_record(name));
    }
}

#[test]
fn an_absolute_top_is_judged_with_no_read_of_the_working_directory() {
    let top = top("lineage-removed");
    let scratch = Scratch::new("lineage-linked-top");
    let linked = scratch.0.join("top");
    symlink(&top.0, &linked).unwrap();
    let here = scratch.0.join("here");
    fs::create_dir(&here).unwrap();
    let name = Path::new(INSTALLS).join("native");
    let found = in_directory(&here, || {
        fs::remove_dir(&here).unwrap();
        let removed = std::env::current_dir().map_err(|error| error.kind());
        (removed, lineage_of(&linked, &name, "unrecorded"))
    });
    assert_eq!(found, (Err(io::ErrorKind::NotFound), Ok(Vec::new())));
}

#[test]
fn an_install_over_the_byte_limit_or_of_no_text_is_a_gap_that_prints_no_value() {
    let top = top("lineage-limit");
    let judged = |install: Value| spoken(lineage_gaps(&envelope_of(install, "unrecorded"), &top.0));
    let limit = usize::try_from(libc::PATH_MAX).unwrap();
    let over: Judged = Ok(vec![format!(
        "the envelope names an install of more than {limit} bytes, no committed record under \
         {INSTALLS}"
    )]);
    let no_text: Judged = Ok(vec![format!(
        "the envelope names an install that is no text, no committed record under {INSTALLS}"
    )]);
    let ended = |bytes: usize, last: u32| {
        let mut text = Text::from("a".repeat(bytes));
        text.push_code_point(last).unwrap();
        Value::String(text)
    };
    let escapes = |count: usize| {
        Value::String(Text::from_code_points(std::iter::repeat_n(0xdc80, count)).unwrap())
    };
    let rows = [
        (ended(8 << 20, 0), &over),
        (ended(8 << 20, 0xd800), &over),
        (ended(limit, u32::from(b'a')), &over),
        (escapes(limit + 1), &over),
        (parsed("7"), &no_text),
        (parsed("null"), &no_text),
        (parsed("true"), &no_text),
        (parsed(r#"["a"]"#), &no_text),
        (parsed("{}"), &no_text),
    ];
    for (install, expected) in rows {
        assert_eq!(&judged(install), expected);
    }

    let within = PathBuf::from("a".repeat(limit));
    assert_eq!(
        lineage_of(&top.0, &within, "unrecorded"),
        no_record(&within)
    );
    let Value::String(escaped) = escapes(limit) else {
        panic!("the escapes are a text");
    };
    let escaped = PathBuf::from(escaped.to_os().unwrap());
    assert_eq!(escaped.as_os_str().len(), limit);
    assert_eq!(
        lineage_of(&top.0, &escaped, "unrecorded"),
        no_record(&escaped)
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
pub(super) const READY: &str = "kernel=6.12.0 modules=vfio-pci,nvme iommu=intel";

/// `console` is a guest run's log: the Cargo header line, the handshake of `ready`, the case's
/// line followed by `reports` in order, `ok`, `summary`, and one `guest-binder: exit` line per
/// entry in `exits`.
pub(super) fn console(ready: &str, reports: &[String], summary: &str, exits: &[&str]) -> String {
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

pub(super) fn recorded_reports() -> Vec<String> {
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
    let console = log.map_or_else(String::new, |log| {
        evidence_text(Path::new("evidence"), "run.txt", log.as_bytes().to_vec())
            .expect("the console decodes")
    });
    let ids = namespace_ids(&parsed(INVENTORY)).expect("the inventory names its members");
    console_gaps(&planted(QEMU, edits), &console, &ids)
        .expect("the console is judged")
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
fn a_console_of_line_feeds_past_its_bound_is_refused_by_the_bound_alone() {
    let flooded = format!("{HEADER}{}", "\n".repeat(CONSOLE_BYTES + 1));
    assert_eq!(
        console_of(Some(&flooded), &[]),
        ["the log reached its bound of 67108864 characters"]
    );
}

#[test]
fn a_console_at_its_bound_is_refused_with_no_line_table_built() {
    let receipt = planted(QEMU, &[]);
    let ids = namespace_ids(&parsed(INVENTORY)).expect("the inventory names its members");
    let built = Cell::new(0_usize);
    let gaps = |console: &str| -> Vec<String> {
        let table = |log| {
            built.set(built.get() + 1);
            console_lines(log)
        };
        let gaps = console_gaps_with(&receipt, console, &ids, table);
        let gaps = gaps.expect("the console is judged");
        gaps.iter().map(ToString::to_string).collect()
    };
    let flooded = format!("{HEADER}{}", "\n".repeat(CONSOLE_BYTES + 1));
    assert_eq!(
        gaps(&flooded),
        ["the log reached its bound of 67108864 characters"]
    );
    assert_eq!(built.get(), 0);
    let honest = console(READY, &recorded_reports(), PASSED, &["0"]);
    assert_eq!(gaps(&honest), [""; 0]);
    assert_eq!(built.get(), 1);
}

/// A log of line feeds one character short of its character bound holds 67,108,863 lines. The
/// line bound refuses it with no line table built. An honest log padded to 1,048,576 lines is
/// judged from one table, and one line more is refused by the bound.
#[test]
fn a_console_past_its_line_bound_is_refused_with_no_line_table_built() {
    const LINES: usize = 1_048_576;
    let receipt = planted(QEMU, &[]);
    let ids = namespace_ids(&parsed(INVENTORY)).expect("the inventory names its members");
    let built = Cell::new(0_usize);
    let gaps = |console: &str| -> Vec<String> {
        let table = |log| {
            built.set(built.get() + 1);
            console_lines(log)
        };
        let gaps = console_gaps_with(&receipt, console, &ids, table);
        let gaps = gaps.expect("the console is judged");
        gaps.iter().map(ToString::to_string).collect()
    };
    let over = ["the log holds more than 1048576 lines"];
    let flooded = format!("{HEADER}{}", "\n".repeat(CONSOLE_BYTES - 1));
    assert_eq!(gaps(&flooded), over);
    assert_eq!(built.get(), 0);

    let honest = console(READY, &recorded_reports(), PASSED, &["0"]);
    let held = console_lines(&honest[HEADER.len()..]).len();
    let padded = |lines: usize| format!("{honest}{}", "\n".repeat(lines - held));
    assert_eq!(console_lines(&padded(LINES)[HEADER.len()..]).len(), LINES);
    assert_eq!(gaps(&padded(LINES)), [""; 0]);
    assert_eq!(built.get(), 1);
    assert_eq!(gaps(&padded(LINES + 1)), over);
    assert_eq!(built.get(), 1);
}

/// The mismatch gap lists 32 of a console's namespace reports and counts the rest. A console of
/// 100 reports near the line's length, each character one that the reason's JSON text writes in
/// twelve bytes, gives a reason inside the 64 MiB a judging child may reply.
#[test]
fn a_console_of_namespace_reports_gives_a_mismatch_gap_inside_the_child_s_reply() {
    let long = "\u{1f600}".repeat(65_000);
    let longest: Vec<String> = (0..100)
        .map(|at| format!("namespace {at} {long}"))
        .collect();
    let gaps = console_of(Some(&console(READY, &longest, PASSED, &["0"])), &[]);
    let mismatch = gaps.first().expect("the console leaves a gap");
    let reply = json::line(&Value::String(Text::from(mismatch.as_str()))).len();
    assert!(
        u32::try_from(reply).is_ok_and(|reply| reply < REJUDGE.bytes()),
        "a reason of {reply} bytes"
    );
    assert!(reply > 32 * 65_000 * 12, "a reason of {reply} bytes");
    let listed = "namespace witnesses differ: expected ['namespace tools ready', \
                  'namespace ns::one passed'], got ['namespace 0 ";
    let shown: String = mismatch.chars().take(160).collect();
    assert!(mismatch.starts_with(listed), "{shown}");
    assert!(mismatch.ends_with("'] and 68 more"));
}

/// The guest reports alone push their refusal's row over `REJUDGE.bytes()`, and so do the
/// expected witnesses.
#[test]
fn a_guest_record_of_long_reports_and_witnesses_is_unqualified_inside_the_child_s_reply() {
    use super::credit::Refused;
    use super::test_support::{listed_bytes, replied};
    let bound = usize::try_from(REJUDGE.bytes()).expect("the bound is a length");
    let long = "\u{1f600}".repeat(65_000);
    let reports: Vec<String> = (0..100)
        .map(|at| format!(r#""report {at} {long}""#))
        .collect();
    let cases: Vec<String> = (0..100)
        .map(|at| format!(r#"{{"id": "ns::{at}::{long}", "deadline_seconds": 30}}"#))
        .collect();
    let listed = |items: &[String]| format!("[{}]", items.join(", "));
    let receipt = planted(QEMU, &[("guest.reports", &listed(&reports))]);
    let inventory = planted(INVENTORY, &[("qemu.namespace_cases", &listed(&cases))]);
    let top = top("envelope-reply");
    let gaps = qualification_gaps(Domain::Qemu, &receipt, &inventory, &top.0)
        .expect("the receipt is judged");
    for opening in [
        "the guest reports ['report 0 ",
        "namespace witnesses differ: expected ['namespace tools ready', 'namespace ns::0::",
    ] {
        let sentence = gaps
            .iter()
            .find(|(_, gap)| gap.to_string().starts_with(opening))
            .unwrap_or_else(|| panic!("no gap opens with {opening}"));
        let refused = Refused {
            code: sentence.0,
            record: Value::Null,
            reason: Value::String(sentence.1.clone()),
        };
        let listed = listed_bytes(&[refused]);
        assert!(listed > bound, "{opening}: a row of {listed} bytes");
    }
    let refusals: Vec<Refused> = gaps
        .into_iter()
        .map(|(code, reason)| Refused {
            code,
            record: Value::Null,
            reason: Value::String(reason),
        })
        .collect();
    let (reply, codes) = replied(&refusals);
    assert!(reply < 1 << 17, "a reply of {reply} bytes");
    assert_eq!(codes, Some(vec!["unqualified".to_owned()]));
}

#[test]
fn an_undecoded_console_and_a_member_of_another_kind_are_faults() {
    let undecoded = evidence_text(Path::new("evidence"), "run.txt", vec![0xff, b'\n']).unwrap_err();
    assert_eq!(undecoded.class(), "UnicodeDecodeError");
    assert_eq!(
        undecoded.to_string(),
        "UnicodeDecodeError: evidence/run.txt: invalid utf-8 sequence of 1 bytes from index 0"
    );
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
