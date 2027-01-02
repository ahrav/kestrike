use std::fs;
use std::path::Path;

use super::{Counted, counts};
use crate::genmc::refusal::Error;
use crate::kani::declaration::{batches, declaration};
use crate::kani::judge::tests::{Fixture, checkout, verified};
use crate::kani::{EXPECTED, INVENTORY, RUN_RECORD, VERUS};
use crate::paths::tests::Scratch;

/// A declaration of three harnesses that holds a count for two of them and none for the new one.
const DECLARATION: &str = r#"{"kani": "0.68.0", "package": "kestrike",
 "cbmc": ["--max-field-sensitivity-array-size", "128"], "batch_budget": {"pr": 2, "scheduled": 2},
 "sources": [], "singles": {"m::a": 1, "m::b": 1, "m::new": 2}, "families": {},
 "checks": {"m::a": 9, "m::b": 9}, "compared": ["m::a", "m::b"], "argument_only": {}, "pr": ["m::a"]}"#;

const COMPARED: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n\
    Thread 0: Checking harness m::new...\nThread 0: \nVERIFICATION RESULT:\n ** 0 of 7 failed\n \
    ** 2 of 2 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\nVerification Time: 1.5s\n\
    Manual Harness Summary:\nComplete - 1 successfully verified harnesses, 0 failures, 1 total.\n";

fn words(result: Result<Counted, Error>) -> String {
    match result.expect_err("the evidence gives no counts") {
        Error::Refusal(refusal) => refusal.reason().to_owned(),
        other => other.to_string(),
    }
}

/// The run measures 4,321 checks for one harness, a number that the declaration does not hold, so the lane's
/// judge refuses this run.
#[test]
fn a_whole_run_gives_what_it_measured_and_names_no_other_harness() {
    let top = checkout();
    let expected = declaration(&top).expect("the declaration loads");
    let planned = batches(&expected, Some("pr")).expect("the profile cuts");
    let first = &planned[0][0];
    let stored = expected.harnesses[first].checks.as_ref().expect("a count");
    let (stored, measured) = (format!("0 of {stored} failed"), "0 of 4321 failed");
    let fixture = Fixture::new();
    fixture.identify();
    fixture.write_runs("pr", |names| {
        let text = verified(names, None);
        if names.contains(first) {
            text.replacen(&stored, measured, 1)
        } else {
            text
        }
    });
    let counted = counts(&top, &fixture.evidence).expect("the run gives its counts");
    let ran: usize = planned.iter().map(Vec::len).sum();
    assert!(
        counted
            .member
            .contains(&format!("    \"{first}\": 4321,\n"))
    );
    assert_eq!(counted.member.lines().count(), ran + 2);
    let declared = expected.harnesses.len();
    assert_eq!(counted.left, (declared - ran, declared));
}

/// Each row spoils one whole run of several batches by one file, and the record is taken again where the row
/// says so, as a run that ended that way records it.
#[test]
fn a_run_that_is_not_whole_gives_no_count() {
    type Spoiled = (&'static str, fn(&Path), bool, &'static str);
    let rows: [Spoiled; 7] = [
        (
            "a batch with no output",
            |evidence| fs::remove_file(evidence.join("kani-2.txt")).expect("removed"),
            false,
            "missing ['kani-2.txt']",
        ),
        (
            "an output of another run beside them",
            |evidence| fs::write(evidence.join("kani-99.txt"), COMPARED).expect("written"),
            false,
            "stray ['kani-99.txt']",
        ),
        (
            "an output of a comparison beside them, with no command",
            |evidence| fs::write(evidence.join("compare-with.txt"), COMPARED).expect("written"),
            false,
            "and compare-with.txt of kani-compare; counts reads one run",
        ),
        (
            "an output that changed behind the record",
            |evidence| fs::write(evidence.join("kani-2.txt"), COMPARED).expect("written"),
            false,
            "differ from the digests",
        ),
        (
            "a batch that failed",
            |evidence| fs::write(evidence.join("kani-2.exit"), "1\n").expect("written"),
            true,
            "exited 1",
        ),
        (
            "a last batch that never ran",
            |evidence| {
                let last = (1..)
                    .take_while(|at| evidence.join(format!("kani-{at}.argv")).exists())
                    .last()
                    .expect("a batch");
                for kind in ["argv", "txt", "exit"] {
                    fs::remove_file(evidence.join(format!("kani-{last}.{kind}"))).expect("removed");
                }
            },
            true,
            "not marked complete",
        ),
        (
            "a cover that failed",
            |evidence| {
                let path = evidence.join("kani-2.txt");
                let text = fs::read_to_string(&path).expect("read");
                let at = text.find(" cover properties satisfied").expect("a cover");
                let line = text[..at].rfind(" ** ").expect("its line") + 4;
                let spoiled = format!("{}0{}", &text[..line], &text[line + 1..]);
                fs::write(path, spoiled).expect("written");
            },
            true,
            "covers",
        ),
    ];
    let top = checkout();
    for (what, spoil, again, reason) in rows {
        let fixture = Fixture::new();
        fixture.identify();
        fixture.write_runs("pr", |names| verified(names, None));
        counts(&top, &fixture.evidence).expect("the whole run gives its counts");
        spoil(&fixture.evidence);
        if again {
            fixture.write_record("pr");
        }
        let words = words(counts(&top, &fixture.evidence));
        assert!(words.contains(reason), "{what}: {words}");
    }
}

/// The evidence of a comparison. Each of `arms` is the name of a run with its exit and its output, and ran under
/// its own command. A name of `beside` that ends with `/` is a directory, and each other one is a file.
fn compared(arms: &[(&str, &str, &str)], beside: &[&str]) -> Result<Counted, Error> {
    let scratch = Scratch::new("kani-counts");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    for (path, text) in [
        (EXPECTED, DECLARATION),
        (VERUS, r#"{"tests": {}}"#),
        (INVENTORY, r#"{"rows": []}"#),
    ] {
        let path = scratch.0.join(path);
        fs::create_dir_all(path.parent().expect("a directory")).expect("the directory is made");
        fs::write(path, text).expect("the declaration is written");
    }
    for (arm, exit, output) in arms {
        let export = evidence.join(format!("compare-{arm}.json"));
        let arguments = if *arm == "with" {
            "--cbmc-args\n--max-field-sensitivity-array-size\n128\n"
        } else {
            ""
        };
        let argv = format!(
            "cargo\nkani\n-p\nkestrike\n--lib\n--exact\n--harness\nm::new\n-j\n2\n--output-format\nterse\n\
             --target-dir\n/target\n-Z\nunstable-options\n--export-json\n{}\n{arguments}",
            export.display()
        );
        for (kind, text) in [("argv", argv.as_str()), ("exit", exit), ("txt", output)] {
            fs::write(evidence.join(format!("compare-{arm}.{kind}")), text)
                .expect("the record is written");
        }
    }
    for name in beside {
        let path = evidence.join(name);
        let made = if name.ends_with('/') {
            fs::create_dir(path)
        } else {
            fs::write(path, "{}")
        };
        made.expect("the entry is made");
    }
    counts(&scratch.0, &evidence)
}

/// The run under the arguments stands alone, beside the whole run without them, which may make the same or a
/// different number of checks, and beside the lane's build directory, which a comparison lays into its evidence
/// where the two places are one. In the last row the run without the arguments failed and was cut short.
#[test]
fn a_comparison_gives_the_count_of_its_run_under_the_arguments() {
    let other = COMPARED.replace("0 of 7 failed", "0 of 8 failed");
    let (with, without) = (("with", "0\n", COMPARED), ("without", "0\n", &*other));
    let cut = &other[..other.find("Manual").expect("the end")];
    for (arms, beside) in [
        (&[with][..], &[][..]),
        (&[without, with], &[]),
        (&[without, with], &["kani-target/", "compare.json"]),
        (&[("without", "0\n", COMPARED), with], &[]),
        (&[("without", "1\n", cut), with], &[]),
    ] {
        let counted = compared(arms, beside).expect("the comparison counts");
        assert_eq!(counted.member, "  \"checks\": {\n    \"m::new\": 7\n  },\n");
        assert_eq!(counted.left, (2, 3));
    }
    let one = COMPARED.replace("2 of 2 cover", "1 of 1 cover");
    for (exit, output, beside, reason) in [
        ("137\n", COMPARED, &[][..], "exited 137"),
        (
            "0\n",
            &one,
            &[],
            "m::new satisfies 1 of 1 covers, declared 2",
        ),
        (
            "0\n",
            &COMPARED[..COMPARED.find("Manual").expect("the end")],
            &[],
            "0 Complete lines",
        ),
        (
            "0\n",
            COMPARED,
            &[RUN_RECORD],
            "the evidence holds kani-run.json of the lane kani",
        ),
        (
            "0\n",
            COMPARED,
            &["kani-99.txt"],
            "the evidence holds kani-99.txt of the lane kani",
        ),
    ] {
        let words = words(compared(&[("with", exit, output)], beside));
        assert!(words.contains(reason), "{words}");
    }
    let empty = Scratch::new("kani-counts-empty");
    let words = words(counts(&checkout(), &empty.0));
    assert!(words.contains("holds no run of the lane kani"), "{words}");
}
