//! The two commands on a workload of kind `io2-served`: `plan` gives the seven lines of the workload's
//! plan, and `dry` on that plan and the workload's tape creates a samples file that holds the three
//! phases and the closing line, the same bytes at a second run. `dry` refuses a plan and a tape
//! of two workload files ahead of the samples file.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::command::{dry, plan};
use super::readers_tests::{PLAN, edited};
use super::support_tests::{WORKLOAD, tape_text, written};
use crate::measure::sha256;
use crate::paths::tests::Scratch;

/// A plan names the workload file it was made from, and the tape's header the one the tape was
/// made from. A dry run on a plan of a second workload file and the first's tape would write a
/// samples file under the first's digest with the second's concurrency and spans: it is an
/// input fault, exit 2, and creates no samples file. The second file differs from the first in
/// its concurrency alone, so every class and row of the tape fits the plan and the digest is the
/// one point that tells the two apart.
#[test]
fn a_dry_run_refuses_a_plan_and_a_tape_of_two_workload_files() {
    let scratch = Scratch::new("measure-drive-two-workloads");
    let second = WORKLOAD.replacen("\"concurrency\": 3", "\"concurrency\": 2", 1);
    let (first_digest, digest) = (
        sha256::hex(WORKLOAD.as_bytes()),
        sha256::hex(second.as_bytes()),
    );
    assert_ne!(digest, first_digest);
    let second = written(&scratch.0, "second.json", &second);
    let made = plan(&second, OsStr::new("case")).expect("the second workload gives a plan");
    let text = PLAN.replacen("concurrency 3", "concurrency 2", 1);
    let text = text.replacen(&first_digest, &digest, 1);
    assert_eq!(made.text(), text, "the concurrency and the digest differ");
    let plan = written(&scratch.0, "plan.txt", &text);
    let tape = written(&scratch.0, "tape.jsonl", &tape_text());
    let samples = scratch.0.join("samples.jsonl");
    let (status, reason) = dry(&plan, &tape, &samples).expect_err("two workload files");
    assert_eq!(status, 2, "{reason}");
    let another = format!(
        "line 1: the header names the workload digest {first_digest}, and the plan names {digest}"
    );
    assert!(reason.ends_with(&another), "{reason}");
    assert!(!samples.exists());
    // The first workload's own plan runs on the same tape.
    let own = written(&scratch.0, "own.txt", PLAN);
    assert_eq!(dry(&own, &tape, &samples), Ok(()));
}

/// A tape that gives a key two classes, or a new key out of its order, is an input fault: the
/// dry run exits 2 ahead of the samples file, where a run on it would blame the cache for the
/// tape's bytes.
#[test]
fn a_dry_run_refuses_a_tape_whose_key_names_two_classes_or_whose_new_key_is_out_of_order() {
    let scratch = Scratch::new("measure-drive-keys");
    let plan = written(&scratch.0, "plan.txt", PLAN);
    let tape = tape_text();
    let other_class = |key: u64, class: u64| (key < 12).then_some((key, (class + 1) % 4));
    let skipped = |key: u64, class: u64| (key >= 12).then_some((key + 1, class));
    let repeated = |key: u64, class: u64| (key == 13).then_some((12, class));
    for (name, text) in [
        ("steady", edited(&tape, "open", other_class)),
        ("saturation", edited(&tape, "saturation", other_class)),
        ("skipped", edited(&tape, "open", skipped)),
        ("repeated", edited(&tape, "open", repeated)),
    ] {
        let tape = written(&scratch.0, &format!("{name}.jsonl"), &text);
        let samples = scratch.0.join(format!("{name}.samples"));
        let (status, reason) = dry(&plan, &tape, &samples).expect_err(name);
        assert_eq!(status, 2, "{name}: {reason}");
        assert!(!samples.exists(), "{name}");
    }
    let whole = written(&scratch.0, "whole.jsonl", &tape);
    let samples = scratch.0.join("whole.samples");
    assert_eq!(dry(&plan, &whole, &samples), Ok(()));
}

#[test]
fn a_dry_run_on_a_plan_and_a_tape_of_kind_io2_closes_and_a_second_run_writes_the_same_bytes() {
    let scratch = Scratch::new("measure-drive");
    let workload = written(&scratch.0, "workload.json", WORKLOAD);
    let made = plan(&workload, OsStr::new("dry-1")).expect("the workload gives a plan");
    let seven = PLAN.replacen("run case", "run dry-1", 1);
    assert!(seven.ends_with(&format!(
        "saturation_s 1\nworkload_sha256 {}\n",
        sha256::hex(WORKLOAD.as_bytes())
    )));
    assert_eq!(made.text(), seven);
    let refused = plan(&workload, OsStr::new("Dry 1")).expect_err("a run outside the form");
    assert!(refused.starts_with("run is not 1 to 64 bytes"), "{refused}");
    let plan = written(&scratch.0, "plan.txt", &seven);
    let tape = written(&scratch.0, "tape.jsonl", &tape_text());
    let first = scratch.0.join("first.jsonl");
    let second = scratch.0.join("second.jsonl");
    assert_eq!(dry(&plan, &tape, &first), Ok(()));
    assert_eq!(dry(&plan, &tape, &second), Ok(()));
    let text = fs::read_to_string(&first).expect("the samples file reads");
    assert_eq!(fs::read_to_string(&second).expect("the file reads"), text);
    // The open asks for the mode 0644 and the umask takes from it: no bit outside it stands.
    let mode = fs::metadata(&first).expect("the samples file's entry");
    let mode = mode.permissions().mode() & 0o7777;
    assert_eq!(mode & !0o644, 0, "the samples file's mode {mode:o}");
    // The header, then each phase opened and closed in its order, then the closing line.
    let lines: Vec<&str> = text.lines().collect();
    let header = "{\"form\":2,\"kind\":\"io2-served\",\"seed\":1,\"workload_sha256\":\"";
    assert!(lines[0].starts_with(header), "{}", lines[0]);
    // The header's last member is the build's own: these cases and the command are one build.
    let built = cfg!(debug_assertions);
    let run = format!(
        "\",\"run\":\"dry-1\",\"members\":{{}},\"zero_unix_us\":0,\"caller\":\"polling\",\
         \"debug_assertions\":{built}}}"
    );
    assert!(lines[0].ends_with(&run), "{}", lines[0]);
    let phases: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("{\"phase\":\""))
        .map(|line| line.split_once(':').expect("a phase line").0)
        .collect();
    let expected = [
        "load\",\"begin_us\"",
        "load\",\"end_us\"",
        "steady\",\"begin_us\"",
        "steady\",\"end_us\"",
        "saturation\",\"begin_us\"",
        "saturation\",\"end_us\"",
    ];
    assert_eq!(phases, expected);
    let rows = lines.iter().filter(|line| line.starts_with('[')).count();
    assert_eq!(rows + 8, lines.len(), "every other line is a row");
    let last = lines.last().expect("a last line");
    assert!(last.starts_with("{\"closed\":{\"hits\":"), "{last}");
    // A samples path that names an entry is refused as an input fault, and the entry stays.
    let (status, reason) = dry(&plan, &tape, &first).expect_err("the entry stands");
    assert_eq!(status, 2, "{reason}");
    assert_eq!(fs::read_to_string(&first).expect("the file reads"), text);
    // A tape whose classes the plan holds no size for is an input fault, and no file is created.
    let two_classes =
        seven
            .replacen("64 123 1883 63", "64 123", 1)
            .replacen("48 48 48 0", "48 48", 1);
    let narrow = written(&scratch.0, "narrow.txt", &two_classes);
    let third = scratch.0.join("third.jsonl");
    let (status, reason) = dry(&narrow, &tape, &third).expect_err("a class with no size");
    assert_eq!(status, 2, "{reason}");
    assert!(
        reason.ends_with("a class the plan holds no size for"),
        "{reason}"
    );
    assert!(!third.exists());
}
