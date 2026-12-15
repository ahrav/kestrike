use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::phase::tests::fresh;

pub fn selected(text: &str) -> BTreeMap<String, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .chunks(2)
        .map(|pair| (pair[0].to_owned(), pair[1].to_owned()))
        .collect()
}

fn declaration() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tlc/expected.json");
    ledger::json(&path).expect("the TLC lane's declaration")
}

pub const DEVICE: &str =
    "--model tla/DeviceMC.tla --config tla/Device.cfg --invariant ServedWhereWritten";

fn refused(selectors: &str, reason: &str) {
    let detail = Selectors::parse(&selected(selectors), &declaration())
        .expect_err("refused selectors")
        .detail;
    assert_eq!(detail, reason, "{selectors}");
}

#[test]
fn a_listed_conjunct_of_the_named_model_is_selected_with_its_commands() {
    let chosen = Selectors::parse(&selected(DEVICE), &declaration()).expect("the selectors");
    assert_eq!(chosen.invariant(), "ServedWhereWritten");
    assert_eq!(chosen.module(), "DeviceMC");
    assert_eq!(chosen.checked(), "Device.judge.cfg");
    assert_eq!(
        chosen
            .sany("/jdk/bin/java", "/tools/tla2tools.jar")
            .join(" "),
        "/jdk/bin/java -cp /tools/tla2tools.jar tla2sany.SANY DeviceMC.tla"
    );
    assert_eq!(
        chosen
            .tlc("/jdk/bin/java", "/tools/tla2tools.jar")
            .join(" "),
        "/jdk/bin/java -Xmx4g -XX:+UseParallelGC -cp /tools/tla2tools.jar tlc2.TLC -workers 1 \
         -fp 0 -seed 1 -config Device.judge.cfg DeviceMC.tla"
    );
}

#[test]
fn typeok_another_models_operator_and_an_unlisted_model_are_refused() {
    let in_device =
        |name: &str| format!("--model tla/DeviceMC.tla --config tla/Device.cfg --invariant {name}");
    let declared = "verification/tlc/expected.json";
    for name in ["TypeOK", "ExactBinding", "Safety", "BlankNeverServed"] {
        let reason = format!("{name} is no Safety conjunct of Device.tla in {declared}");
        refused(&in_device(name), &reason);
    }
    refused(
        "--model tla/TenureMC.tla --config tla/Tenure.cfg --invariant NoEpochReuse",
        &format!("{declared} lists no conjuncts of Tenure.tla"),
    );
}

#[test]
fn selectors_of_two_models_or_another_form_are_refused() {
    let cases = [
        (
            "--model tla/DeviceMC.tla --config tla/Identity.cfg --invariant ServedWhereWritten",
            "--model tla/DeviceMC.tla and --config tla/Identity.cfg name two models",
        ),
        (
            "--model tla/Device.tla --config tla/Device.cfg --invariant ServedWhereWritten",
            "--model tla/Device.tla is not tla/<Model>MC.tla",
        ),
        (
            "--model tla/../DeviceMC.tla --config tla/Device.cfg --invariant ServedWhereWritten",
            "--model tla/../DeviceMC.tla is not tla/<Model>MC.tla",
        ),
        (
            "--model tla/DeviceMC.tla --config Device.cfg --invariant ServedWhereWritten",
            "--config Device.cfg is not tla/<Model>.cfg",
        ),
        (
            "--model tla/MC.tla --config tla/.cfg --invariant ServedWhereWritten",
            "--model tla/MC.tla is not tla/<Model>MC.tla",
        ),
    ];
    for (text, reason) in cases {
        refused(text, reason);
    }
}

pub const DEVICE_CFG: &str =
    "\\* Two devices under one name, generations 0 to 2, three format IDs and two
\\* deciders, under the provider's statement that the predecessor has ended.
CONSTANTS
    Devices = {1, 2}
    Gens = {0, 1, 2}
    Ids = {1, 2, 3}
    Deciders = {1, 2}
    PredecessorEnded = TRUE
SPECIFICATION Spec
INVARIANTS TypeOK Safety
";

const LIFECYCLE_TAIL: &str = "SPECIFICATION Spec
PROPERTY ClosedIsFinal
INVARIANTS TypeOK Safety
";

#[test]
fn the_configuration_checks_typeok_and_the_conjunct_alone() {
    let device = configuration(DEVICE_CFG, "ServedWhereWritten").expect("the configuration");
    let expected = DEVICE_CFG.replace(
        "INVARIANTS TypeOK Safety",
        "INVARIANTS TypeOK ServedWhereWritten",
    );
    assert_eq!(device, expected);
    let lifecycle = configuration(LIFECYCLE_TAIL, "OneDone").expect("the configuration");
    assert_eq!(lifecycle, "SPECIFICATION Spec\nINVARIANTS TypeOK OneDone\n");
    let single = configuration("INVARIANT Safety\r\nPROPERTIES Live Fair\n", "OneDone");
    assert_eq!(
        single.expect("the configuration"),
        "INVARIANTS TypeOK OneDone\n"
    );
    let commented = "INVARIANTS TypeOK Safety\n    \\* a note\n\nSPECIFICATION Spec\n";
    let kept = configuration(commented, "Safe").expect("a configuration with a comment");
    assert_eq!(
        kept,
        "INVARIANTS TypeOK Safe\n    \\* a note\n\nSPECIFICATION Spec\n"
    );
}

#[test]
fn a_configuration_without_one_whole_invariants_line_is_refused() {
    let cases = [
        (
            "SPECIFICATION Spec\n",
            "the configuration holds 0 INVARIANTS lines",
        ),
        (
            "INVARIANTS TypeOK\nINVARIANT Safety\n",
            "the configuration holds 2 INVARIANTS lines",
        ),
        (
            "INVARIANTS TypeOK\n    Safety\n",
            "the configuration's section on line 1 continues past its line",
        ),
        (
            "INVARIANTS\n    TypeOK Safety\n",
            "the configuration's section on line 1 continues past its line",
        ),
        (
            "INVARIANTS TypeOK Safety\nPROPERTY\n    Live\n",
            "the configuration's section on line 2 continues past its line",
        ),
        (
            "INVARIANTS TypeOK\nSafety\n",
            "the configuration's section on line 1 continues past its line",
        ),
        (
            "PROPERTY Live\n    \\* a note\n    Other\nINVARIANTS TypeOK\n",
            "the configuration's section on line 1 continues past its line",
        ),
        (
            "INVARIANTS TypeOK\n(* a block *)\n",
            "the configuration holds a (* block comment",
        ),
        (
            "SPECIFICATION Spec\n(*\nINVARIANTS TypeOK Safety\n*)\n",
            "the configuration holds a (* block comment",
        ),
        (
            "CONSTANTS\n    N = 1\n    PROPERTY Live\nINVARIANTS TypeOK Safety\n",
            "the configuration's line 3 holds a section keyword past its first word",
        ),
        (
            "SPECIFICATION Spec INVARIANT Other\nINVARIANTS TypeOK Safety\n",
            "the configuration's line 1 holds a section keyword past its first word",
        ),
    ];
    for (text, reason) in cases {
        let detail = configuration(text, "Safe")
            .expect_err("a refused configuration")
            .detail;
        assert_eq!(detail, reason, "{text:?}");
    }
}

#[test]
fn the_copy_gets_the_rewritten_configuration_beside_the_models() {
    let scratch = fresh();
    let dir = scratch.path().join("tla");
    std::fs::create_dir(&dir).expect("the models' directory");
    std::fs::write(dir.join("Device.cfg"), DEVICE_CFG).expect("the configuration");
    let chosen = Selectors::parse(&selected(DEVICE), &declaration()).expect("the selectors");
    chosen
        .prepare(scratch.path())
        .expect("the rewritten configuration");
    let written = std::fs::read_to_string(dir.join("Device.judge.cfg")).expect("its text");
    assert_eq!(
        written,
        configuration(DEVICE_CFG, "ServedWhereWritten").expect("the rewrite")
    );
    assert!(
        written.ends_with("INVARIANTS TypeOK ServedWhereWritten\n"),
        "{written}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("Device.cfg")).expect("the original"),
        DEVICE_CFG
    );
    let again = chosen
        .prepare(scratch.path())
        .expect_err("an existing file")
        .detail;
    assert!(again.contains("Device.judge.cfg"), "{again}");
}

pub const JAVA: &str = "openjdk version \"21.0.12.1\" 2026-08-18 LTS
OpenJDK Runtime Environment Temurin-21.0.12.1+1 (build 21.0.12.1+1-LTS)
OpenJDK 64-Bit Server VM Temurin-21.0.12.1+1 (build 21.0.12.1+1-LTS, mixed mode, sharing)
";

pub const MANIFEST_TEXT: &str = "Manifest-Version: 1.0\r\nAnt-Version: Apache Ant 1.10.12\r\n\
Created-By: 17.0.20.1+1 (Eclipse Adoptium)\r\nBuilt-By: runner\r\nBuild-Tag: ${env.BUILD_TAG}\r\n\
Build-Rev: ${Build-Rev}\r\nBuild-TimeStamp: 2026-10-06T01:43:38.313Z\r\n\
Implementation-Title: TLA+ Tools\r\nImplementation-Version: 2.0 2026-10-06\r\n\
Implementation-Vendor: Microsoft Corp.\r\nMain-class: tlc2.TLC\r\nX-Git-Branch: master\r\n\
X-Git-Tag: \r\nX-Git-Revision: 94d0c5070852b37b801bb8998c436383ab7ee37b\r\n\
X-Git-ShortRevision: 94d0c50\r\nX-Git-BuildNumber: master__94d0c50\r\n\
X-Git-Commits-Count: 9029\r\nApplication-Name: TLC\r\npermissions: all-permissions\r\n\
Class-Path: CommunityModules-deps.jar CommunityModules.jar\r\n\r\n";

#[test]
fn the_java_probe_reads_the_quoted_version_of_the_first_line() {
    let first = "openjdk version \"21.0.12.1\" 2026-08-18 LTS";
    assert_eq!(java_version(JAVA), Some((first, "21.0.12.1")));
    for err in [
        "",
        "openjdk 21.0.12.1\n",
        "open jdk version \"21\"\n",
        "openjdk version \"\"\n",
    ] {
        assert_eq!(java_version(err), None, "{err:?}");
    }
    let later = format!("Picked up JAVA_TOOL_OPTIONS: -Xss2m\n{JAVA}");
    assert_eq!(java_version(&later), None);
}

#[test]
fn the_manifest_gives_its_one_whole_implementation_version() {
    let line = "Implementation-Version: 2.0 2026-10-06";
    assert_eq!(
        manifest_version(MANIFEST_TEXT),
        Some((line, "2.0 2026-10-06"))
    );
    let cases = [
        "Manifest-Version: 1.0\n\nName: a\nImplementation-Version: 9\n",
        "Implementation-Version: 2.0\r\nImplementation-Version: 2.0\r\n",
        "Implementation-Version: \n",
        "Implementation-Version: 2.0\n  2026-10-06\n",
        "",
    ];
    for text in cases {
        assert_eq!(manifest_version(text), None, "{text:?}");
    }
    assert_eq!(
        extract("/jdk/bin/java", "/tools/tla2tools.jar").join(" "),
        "/jdk/bin/java -m jdk.jartool/sun.tools.jar.Main --extract --file /tools/tla2tools.jar \
         META-INF/MANIFEST.MF"
    );
}

pub const SANY_PASSED: &str = "
****** SANY2 Version 2.2 created 08 July 2020

Semantic processing of module Naturals
Semantic processing of module Sequences
Semantic processing of module Device
Semantic processing of module DeviceMC
Linting of module Device
Linting of module DeviceMC
";

pub const SANY_SEMANTIC: &str = "
****** SANY2 Version 2.2 created 08 July 2020

Semantic processing of module Naturals
Semantic processing of module Sequences
Semantic processing of module Device
Semantic errors:

*** Errors: 1

line 337, col 33 to line 337, col 42 of module Device

Unknown operator: `Undefinedd'.


Semantic processing of module DeviceMC
Semantic errors:

*** Errors: 1

line 337, col 33 to line 337, col 42 of module Device

Unknown operator: `Undefinedd'.


";

const SANY_PARSE: &str = "
****** SANY2 Version 2.2 created 08 July 2020

***Parse Error***
Encountered \"====\" at line 3, column 1 and token \"+\" 

Residual stack trace follows:
ExtendableExpr starting at line 3, column 1.

Fatal errors while parsing TLA+ spec in file Bad.tla

In module Bad

Could not parse module Bad from file Bad.tla
*** Errors: 1
";

#[test]
fn sany_admits_a_processed_module_alone() {
    sany(0, SANY_PASSED, "", "DeviceMC").expect("a parsed module");
    let cases = [
        (0, SANY_SEMANTIC, "SANY refused DeviceMC: *** Errors: 1"),
        (255, SANY_PARSE, "SANY refused DeviceMC: ***Parse Error***"),
        (1, SANY_PASSED, "SANY exited 1 without processing DeviceMC"),
        (
            0,
            "Semantic processing of module Device\n",
            "SANY exited 0 without processing DeviceMC",
        ),
    ];
    for (code, out, reason) in cases {
        let detail = sany(code, out, "", "DeviceMC")
            .expect_err("a refused parse")
            .detail;
        assert_eq!(detail, reason);
    }
    let (out, err) = starved();
    let incomplete = Verdict::new(Outcome::Incomplete, "SANY ran out of Java heap memory");
    for (out, err) in [(out.as_str(), err), ("", err), (err, "")] {
        let starved = sany(1, out, err, "DeviceMC").expect_err("a starved parse");
        assert_eq!(starved, incomplete);
    }
}

#[test]
fn each_model_configuration_of_the_tree_rewrites_to_one_invariants_line() {
    let tla = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tla");
    let declared = declaration();
    let models = declared["models"].as_object().expect("the models");
    assert!(!models.is_empty());
    for (model, conjuncts) in models {
        let stem = model.strip_suffix(".tla").expect("a module file");
        let text = ledger::text(&tla.join(format!("{stem}.cfg"))).expect("the configuration");
        let first = conjuncts[0].as_str().expect("a conjunct");
        let rewritten = configuration(&text, first).expect("the rewrite");
        let invariants: Vec<&str> = rewritten
            .lines()
            .filter(|line| line.starts_with("INVARIANT"))
            .collect();
        assert_eq!(
            invariants,
            [format!("INVARIANTS TypeOK {first}")],
            "{model}"
        );
        assert!(!rewritten.contains("PROPERTY"), "{model}");
    }
}

const BANNER: &str = "TLC2 Version 2026.10.06.014338 (rev: 94d0c50)
Running breadth-first search Model-Checking with fp 0 and seed 1 with 1 worker on 32 cores \
with 3641MB heap and 64MB offheap memory [pid: 183511] (Linux 6.12.115-140.213.amzn2023.aarch64 \
aarch64, Eclipse Adoptium 21.0.12.1 64bit, MSBDiskFPSet, DiskStateQueue).
Semantic processing of module Naturals
Semantic processing of module DeviceMC
Linting of module DeviceMC
Starting... (2026-12-15 05:56:56)
Computing initial states...
";

const CHECKED: &str = "\
Finished computing initial states: 1 distinct state generated at 2026-12-15 05:56:56.
Progress(20) at 2026-12-15 05:56:59: 758,945 states generated (758,945 s/min), 216,340 distinct \
states found (216,340 ds/min), 54,356 states left on queue.
Model checking completed. No error has been found.
  Estimates of the probability that TLC did not check all reachable states
  because two distinct states had the same fingerprint:
  calculated (optimistic):  val = 5.3E-8
  based on the actual fingerprints:  val = 6.4E-9
2410133 states generated, 514544 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 30.
The average outdegree of the complete state graph is 1 (minimum is 0, the maximum 5 and the \
95th percentile is 3).
Finished in 08s at (2026-12-15 05:57:04)
";

const VIOLATED: &str = "\
Finished computing initial states: 1 distinct state generated at 2026-12-15 05:57:05.
Error: Invariant ServedWhereWritten is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\\ served = {}

State 16: <Serve([dev |-> 1, gen |-> 0]) line 207, col 5 to line 210, col 64 of module Device>
/\\ served = {[dev |-> 2, gen |-> 1, tag |-> [dev |-> 1, gen |-> 0], ids |-> {2}]}

122145 states generated, 41759 distinct states found, 15797 states left on queue.
The depth of the complete state graph search is 16.
Finished in 00s at (2026-12-15 05:57:06)
Trace exploration spec path: ./DeviceMC_TTrace_1797314225.tla
";

const STARVED: &str = "\
Finished computing initial states: 1 distinct state generated at 2026-12-15 05:57:06.
Error: Java ran out of memory.  Running Java with a larger memory allocation
pool (heap) may fix this.  But it won't help if some state has an enormous
number of successor states, or if TLC must compute the value of a huge set.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\\ served = {}

96296 states generated, 33360 distinct states found, 12967 states left on queue.
The depth of the complete state graph search is 15.
Finished in 04s at (2026-12-15 05:57:10)
";

const STARVED_ERR: &str = "\
Exception in thread \"TLCStatePoolReader\" java.lang.OutOfMemoryError: GC overhead limit exceeded
\tat tlc2.value.impl.RecordValue.createFrom(RecordValue.java:766)
";

pub const EMPTY: &str = "\
Finished computing initial states: 0 distinct states generated at 2026-12-15 05:57:11.
Model checking completed. No error has been found.
  Estimates of the probability that TLC did not check all reachable states
  because two distinct states had the same fingerprint:
  calculated (optimistic):  val = 0.0
0 states generated, 0 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 0.
Finished in 00s at (2026-12-15 05:57:11)
";

const AT_INIT: &str = "\
Error: Invariant Safe is violated by the initial state:
x = 1

Finished in 00s at (2026-12-15 05:57:11)
";

const DEADLOCKED: &str = "\
Finished computing initial states: 1 distinct state generated at 2026-12-15 05:57:11.
Error: Deadlock reached.
Error: The behavior up to this point is:
State 1: <Initial predicate>
x = 0

State 2: <Next line 6, col 9 to line 6, col 23 of module Dead>
x = 1

2 states generated, 2 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 2.
Finished in 00s at (2026-12-15 05:57:11)
Trace exploration spec path: ./Dead_TTrace_1797314231.tla
";

pub fn empty() -> String {
    format!("{BANNER}{EMPTY}")
}

pub fn checked() -> String {
    format!("{BANNER}{CHECKED}")
}

pub fn violated() -> String {
    format!("{BANNER}{VIOLATED}")
}

pub fn starved() -> (String, &'static str) {
    (format!("{BANNER}{STARVED}"), STARVED_ERR)
}

fn run(body: &str) -> String {
    format!("{BANNER}{body}")
}

fn judged(code: i32, body: &str) -> Verdict {
    verdict(code, &run(body), "", "ServedWhereWritten")
}

#[test]
fn a_completed_search_over_some_states_is_credited() {
    assert_eq!(
        verdict(0, &checked(), "", "ServedWhereWritten"),
        Verdict::new(
            Outcome::Credited,
            "TLC checked TypeOK and ServedWhereWritten over 514544 distinct states"
        )
    );
}

#[test]
fn a_violated_conjunct_or_typeok_is_a_mismatch_naming_it() {
    assert_eq!(
        verdict(12, &violated(), "", "ServedWhereWritten"),
        Verdict::new(
            Outcome::Mismatch,
            "TLC: invariant ServedWhereWritten is violated"
        )
    );
    let typed = VIOLATED.replace("Invariant ServedWhereWritten", "Invariant TypeOK");
    assert_eq!(
        judged(12, &typed),
        Verdict::new(Outcome::Mismatch, "TLC: invariant TypeOK is violated")
    );
    assert_eq!(
        verdict(12, &run(AT_INIT), "", "Safe"),
        Verdict::new(Outcome::Mismatch, "TLC: invariant Safe is violated")
    );
    assert_eq!(
        judged(11, DEADLOCKED),
        Verdict::new(Outcome::Mismatch, "TLC: deadlock reached")
    );
}

#[test]
fn a_search_over_no_state_is_an_unmet_witness() {
    assert_eq!(
        judged(0, EMPTY),
        Verdict::new(
            Outcome::Mismatch,
            "TLC checked TypeOK and ServedWhereWritten over 0 distinct states"
        )
    );
}

#[test]
fn java_out_of_memory_is_incomplete() {
    let incomplete = Verdict::new(Outcome::Incomplete, "TLC ran out of Java heap memory");
    let (out, err) = starved();
    assert_eq!(verdict(1, &out, err, "ServedWhereWritten"), incomplete);
    assert_eq!(verdict(1, &out, "", "ServedWhereWritten"), incomplete);
    assert_eq!(verdict(1, &run(""), err, "ServedWhereWritten"), incomplete);
}

#[test]
fn output_outside_the_decision_lines_is_a_tool_failure() {
    let other = VIOLATED.replace(
        "Invariant ServedWhereWritten",
        "Invariant SupersededNeverServed",
    );
    let twice = CHECKED.replace(COMPLETED, &format!("{COMPLETED}\n{COMPLETED}"));
    let counted = CHECKED.replace(
        "2410133 states generated",
        "2410133 states generated, 514544 distinct states found, 0 states left on queue.\n\
         2410133 states generated",
    );
    let undefined = "Error: The invariant Gone specified in the configuration file is not \
                     defined in the specification.\n";
    let erred = format!("{CHECKED}Error: TLC threw an unexpected exception.\n");
    let no_line = "TLC exited 0 with no verdict line: no error line";
    let cases = [
        (
            12,
            other.as_str(),
            "TLC exited 12 with no verdict line: Error: Invariant SupersededNeverServed is violated.",
        ),
        (
            1,
            CHECKED,
            "TLC exited 1 with no verdict line: no error line",
        ),
        (
            12,
            CHECKED,
            "TLC exited 12 with no verdict line: no error line",
        ),
        (
            0,
            VIOLATED,
            "TLC exited 0 with no verdict line: Error: Invariant ServedWhereWritten is violated.",
        ),
        (0, twice.as_str(), no_line),
        (
            0,
            erred.as_str(),
            "TLC exited 0 with no verdict line: Error: TLC threw an unexpected exception.",
        ),
        (0, counted.as_str(), no_line),
        (0, "", no_line),
        (
            150,
            undefined,
            "TLC exited 150 with no verdict line: Error: The invariant Gone specified",
        ),
        (
            11,
            VIOLATED,
            "TLC exited 11 with no verdict line: Error: Invariant ServedWhereWritten",
        ),
    ];
    for (code, body, reason) in cases {
        let found = judged(code, body);
        assert_eq!(found.outcome, Outcome::ToolFailure, "{body}");
        assert!(found.detail.starts_with(reason), "{}", found.detail);
    }
}
