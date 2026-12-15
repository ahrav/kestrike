use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::*;

pub const DECLARATION: &str = "verification/tlc/expected.json";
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

const DECLARED: &str = r#"{"models": {
    "Device.tla": ["ServedWhereWritten", "SupersededNeverServed", "PROPERTY", "\\*note", "TRUE"],
    "Identity.tla": ["ExactBinding"]
}}"#;

fn refused(selectors: &str, reason: &str) {
    let declared: Value = serde_json::from_str(DECLARED).expect("a declaration");
    let detail = Selectors::parse(&selected(selectors), &declared, DECLARATION)
        .expect_err("refused selectors")
        .detail;
    assert_eq!(detail, reason, "{selectors}");
}

pub fn device(invariant: &str) -> Selectors {
    Selectors {
        model: "Device".to_owned(),
        invariant: invariant.to_owned(),
    }
}

#[test]
fn a_listed_conjunct_of_the_named_model_is_selected_with_its_commands() {
    let chosen =
        Selectors::parse(&selected(DEVICE), &declaration(), DECLARATION).expect("the selectors");
    assert_eq!(chosen, device("ServedWhereWritten"));
    assert_eq!(chosen.module(), "DeviceMC");
    assert_eq!(chosen.checked(), "Device.ServedWhereWritten.judge.cfg");
    let (java, jar) = ("/jdk dir/bin/java", "/tools dir/tla2tools.jar");
    assert_eq!(
        chosen.sany(java, jar).expect("the SANY command"),
        [java, "-cp", jar, "tla2sany.SANY", "DeviceMC.tla"]
    );
    assert_eq!(
        chosen.tlc(java, jar).expect("the TLC command"),
        [
            java,
            "-Xmx4g",
            "-XX:+UseParallelGC",
            "-cp",
            jar,
            "tlc2.TLC",
            "-workers",
            "1",
            "-fp",
            "0",
            "-seed",
            "1",
            "-config",
            "Device.ServedWhereWritten.judge.cfg",
            "DeviceMC.tla",
        ]
    );
    let other = device("SupersededNeverServed");
    assert_ne!(
        chosen.tlc(java, jar).expect("a command"),
        other.tlc(java, jar).expect("a command")
    );
}

#[test]
fn a_jar_java_reads_as_more_than_one_class_path_entry_is_refused() {
    let chosen = device("ServedWhereWritten");
    for jar in ["/tools/a:b/tla2tools.jar", "/tools/*", "/"] {
        let detail = format!("{jar} is no single absolute Java class path entry");
        let sany = chosen
            .sany("/jdk/bin/java", jar)
            .expect_err("a refused jar");
        assert_eq!(sany, refuse(detail.clone()), "{jar}");
        let tlc = chosen.tlc("/jdk/bin/java", jar).expect_err("a refused jar");
        assert_eq!(tlc, refuse(detail), "{jar}");
    }
}

#[test]
fn typeok_or_safety_listed_as_a_conjunct_is_refused() {
    let declared: Value =
        serde_json::from_str(r#"{"models": {"Device.tla": ["TypeOK", "Safety", "WF_Safe"]}}"#)
            .expect("a declaration");
    let text = "--model tla/DeviceMC.tla --config tla/Device.cfg --invariant WF_Safe";
    let detail = Selectors::parse(&selected(text), &declared, DECLARATION)
        .expect_err("a name TLC splits")
        .detail;
    assert_eq!(
        detail,
        "WF_Safe of verification/tlc/expected.json is no TLA+ operator name"
    );
    for name in ["TypeOK", "Safety"] {
        let text = format!("--model tla/DeviceMC.tla --config tla/Device.cfg --invariant {name}");
        let detail = Selectors::parse(&selected(&text), &declared, DECLARATION)
            .expect_err("a listed TypeOK or Safety")
            .detail;
        assert_eq!(
            detail,
            format!(
                "{name} of verification/tlc/expected.json is no single conjunct: the judge checks \
                 TypeOK beside it, and Safety is their conjunction"
            )
        );
    }
}

#[test]
fn many_invariant_headers_are_refused_before_any_is_rewritten() {
    let name = format!("S{}", "a".repeat(600));
    let text = format!("INVARIANT {name}\n").repeat(30_000);
    let refused = configuration(&text, &name).expect_err("many headers");
    assert_eq!(
        refused,
        refuse("the configuration holds 30000 INVARIANT or INVARIANTS sections")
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
    for name in ["PROPERTY", "\\*note", "TRUE"] {
        let reason = format!("{name} of {declared} is no TLA+ operator name");
        refused(&in_device(name), &reason);
    }
    refused(
        "--model tla/TenureMC.tla --config tla/Tenure.cfg --invariant NoEpochReuse",
        &format!("{declared} lists no conjuncts of Tenure.tla"),
    );
    let chosen = |text: &str| {
        let declared: Value = serde_json::from_str(DECLARED).expect("a declaration");
        Selectors::parse(&selected(text), &declared, DECLARATION).expect("listed selectors")
    };
    let identity = "--model tla/IdentityMC.tla --config tla/Identity.cfg --invariant ExactBinding";
    assert_eq!(chosen(identity).invariant(), "ExactBinding");
    assert_eq!(chosen(DEVICE), device("ServedWhereWritten"));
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
    let cases = [
        (
            "INVARIANT Safety\r\nPROPERTIES Live Fair\n",
            "INVARIANTS TypeOK Safe\n",
        ),
        (
            "INVARIANTS TypeOK Safety\n    \\* a note\n\nSPECIFICATION Spec\n",
            "INVARIANTS TypeOK Safe\n    \\* a note\n\nSPECIFICATION Spec\n",
        ),
        (
            "\\* PROPERTY and INVARIANT in a comment\nINVARIANTS TypeOK Safety \\* CONSTRAINT N\n\
             SPECIFICATION Spec \\* VIEW V\n",
            "\\* PROPERTY and INVARIANT in a comment\nINVARIANTS TypeOK Safe\n\
             SPECIFICATION Spec \\* VIEW V\n",
        ),
        (
            "CONSTANTS\n    Name = \"a \\\\* PROPERTY b\"\n    Cover <- OneRange\n    X <- Safe\n\
             INVARIANTS TypeOK Safety\n",
            "CONSTANTS\n    Name = \"a \\\\* PROPERTY b\"\n    Cover <- OneRange\n    X <- Safe\n\
             INVARIANTS TypeOK Safe\n",
        ),
    ];
    for (text, rewritten) in cases {
        let found = configuration(text, "Safe").expect("a configuration");
        assert_eq!(found, rewritten, "{text:?}");
    }
    let text = "INVARIANTS TypeOK Safety\n_RL_REWARD Other\nPROPERTY Live\n_RL_REWARD B\n";
    let found = configuration(text, "Safe").expect("a configuration");
    assert_eq!(
        found,
        "INVARIANTS TypeOK Safe\n_RL_REWARD Other\n_RL_REWARD B\n"
    );
}

#[test]
fn a_configuration_with_a_check_beside_the_conjunct_is_refused() {
    for keyword in ["POSTCONDITION", "POSTCONDITIONS", "_POSSIBLE", "_PERIODIC"] {
        let text = format!("INVARIANTS TypeOK Safety\n{keyword} Other\nSPECIFICATION Spec\n");
        let refused = configuration(&text, "Safe").expect_err("another check");
        let reason = format!(
            "the configuration holds a {keyword} section, a check beside the row's conjunct"
        );
        assert_eq!(refused, refuse(reason), "{text:?}");
    }
}

#[test]
fn a_token_that_tlc_splits_inside_a_word_is_refused_or_split_as_tlc_splits_it() {
    let bound = configuration(
        "CONSTANTS\n    Pad = SF_Safe = TRUE\nINVARIANTS TypeOK Safe\n",
        "Safe",
    )
    .expect_err("a binding behind SF_");
    assert_eq!(
        bound,
        refuse("the configuration binds Safe, which the judge checks")
    );
    let hidden = configuration(
        "INVARIANTS TypeOK Safe\nCONSTANTS\n    N = WF_CONSTRAINT\n",
        "Safe",
    )
    .expect_err("a keyword behind WF_");
    assert_eq!(
        hidden,
        refuse(
            "the configuration's line 3 holds the section keyword CONSTRAINT outside its first \
             column"
        )
    );
    let split = "the configuration's line 2 holds a token that TLC splits inside a word";
    let adjacent = "INVARIANTS TypeOK Safe\nCONSTANTS\n    N = a \\/\\XCONSTRAINT\n";
    let refused = configuration(adjacent, "Safe").expect_err("a backslash operator behind \\/");
    assert_eq!(
        refused,
        refuse("the configuration's line 3 holds a token that TLC splits inside a word")
    );
    let hidden = "INVARIANTS TypeOK Safe\nCONSTANTS\n    N = a /\\* CONSTRAINT X\n";
    let refused = configuration(hidden, "Safe").expect_err("a keyword behind /\\");
    assert_eq!(
        refused,
        refuse(
            "the configuration's line 3 holds the section keyword CONSTRAINT outside its first \
             column"
        )
    );
    for value in ["x \\in S", "<<a>>_v", "[a]_v", "\u{27e8}a\u{27e9}_v"] {
        let text = format!("INVARIANTS TypeOK Safe\nCONSTANT N = {value}\n");
        let refused = configuration(&text, "Safe").expect_err("a split token");
        assert_eq!(refused, refuse(split), "{value}");
    }
    let kept = configuration(
        "CONSTANTS\n    Name = \"WF_a \\\\in b\"\nINVARIANTS TypeOK Safety\n",
        "Safe",
    )
    .expect("the same words inside a string");
    assert_eq!(
        kept,
        "CONSTANTS\n    Name = \"WF_a \\\\in b\"\nINVARIANTS TypeOK Safe\n"
    );
}

#[test]
fn a_configuration_without_one_whole_invariants_line_is_refused() {
    let section = |keyword: &str, line: usize| {
        format!("the configuration's {keyword} section on line {line} continues past its line")
    };
    let bare = |keyword: &str, line: usize| {
        format!("the configuration's {keyword} header on line {line} holds no value")
    };
    let placed = |line: usize, keyword: &str| {
        format!(
            "the configuration's line {line} holds the section keyword {keyword} outside its \
             first column"
        )
    };
    let block = "the configuration holds a (* block comment".to_owned();
    let cases = [
        (
            "SPECIFICATION Spec\n",
            "the configuration holds 0 INVARIANT or INVARIANTS sections".to_owned(),
        ),
        (
            "INVARIANTS TypeOK\nINVARIANT Safety\n",
            "the configuration holds 2 INVARIANT or INVARIANTS sections".to_owned(),
        ),
        ("INVARIANTS TypeOK\n    Safety\n", section("INVARIANTS", 1)),
        ("INVARIANTS\n    TypeOK Safety\n", bare("INVARIANTS", 1)),
        (
            "INVARIANTS TypeOK Safety\nPROPERTY\n    Live\n",
            bare("PROPERTY", 2),
        ),
        ("INVARIANTS TypeOK\nSafety\n", section("INVARIANTS", 1)),
        (
            "PROPERTY Live\n    \\* a note\n    Other\nINVARIANTS TypeOK\n",
            section("PROPERTY", 1),
        ),
        ("INVARIANTS\nSPECIFICATION Spec\n", bare("INVARIANTS", 1)),
        ("INVARIANT }\nSPECIFICATION Spec\n", bare("INVARIANT", 1)),
        ("INVARIANT 123\nSPECIFICATION Spec\n", bare("INVARIANT", 1)),
        (
            "SPECIFICATION Spec\nINVARIANTS \\* a note\n",
            bare("INVARIANTS", 2),
        ),
        (
            "PROPERTIES\nINVARIANTS TypeOK Safety\n",
            bare("PROPERTIES", 1),
        ),
        ("INVARIANTS TypeOK\n(* a block *)\n", block.clone()),
        (
            "SPECIFICATION Spec\n(*\nINVARIANTS TypeOK Safety\n*)\n",
            block,
        ),
        (
            "CONSTANTS\n    N = 1\n    PROPERTY Live\nINVARIANTS TypeOK Safety\n",
            placed(3, "PROPERTY"),
        ),
        (
            "SPECIFICATION Spec INVARIANT Other\nINVARIANTS TypeOK Safety\n",
            placed(1, "INVARIANT"),
        ),
        (
            "CONSTANTS\n    N = {1, 2}PROPERTY Live\nINVARIANTS TypeOK Safety\n",
            placed(2, "PROPERTY"),
        ),
        (
            "CONSTANTS\n    S = \"a\"INVARIANT X\nINVARIANTS TypeOK Safety\n",
            placed(2, "INVARIANT"),
        ),
        (
            "CONSTANTS\n    S = \"a\\\\*\" PROPERTY Live\nINVARIANTS TypeOK Safety\n",
            placed(2, "PROPERTY"),
        ),
        (
            "INVARIANTS TypeOK Safety \\* a note\rPROPERTY Live\n",
            "the configuration holds a carriage return outside a CRLF line end".to_owned(),
        ),
        (
            "CONSTANTS\n    S = \"abc\nINVARIANTS TypeOK Safety\n",
            "the configuration's line 2 holds an unclosed string".to_owned(),
        ),
    ];
    for (text, reason) in cases {
        let refused = configuration(text, "Safe").expect_err("a refused configuration");
        assert_eq!(refused, refuse(reason), "{text:?}");
    }
    for keyword in ["POSTCONDITIONS", "_PERIODIC", "_RL_REWARD", "_POSSIBLE"] {
        let text = format!("INVARIANTS TypeOK Safety {keyword} Other\n");
        let refused = configuration(&text, "Safe").expect_err("a refused configuration");
        assert_eq!(refused, refuse(placed(1, keyword)), "{text:?}");
    }
}

#[test]
fn a_configuration_past_its_token_or_line_bound_is_refused() {
    let head = "INVARIANTS TypeOK Safety\n";
    let punctuation = format!("{head}{}\n", "}".repeat(TOKENS));
    let refused = configuration(&punctuation, "Safety").expect_err("too many tokens");
    let tokens = format!("the configuration holds more than {TOKENS} tokens");
    assert_eq!(refused, refuse(tokens));
    let at_bound = format!("{head}{}\n", "}".repeat(TOKENS - 3));
    let at_bound = configuration(&at_bound, "Safety").expect_err("a stray line");
    assert_eq!(
        at_bound,
        refuse("the configuration's INVARIANTS section on line 1 continues past its line")
    );
    let blank = format!("{head}{}", "\n".repeat(LINES));
    let refused = configuration(&blank, "Safety").expect_err("too many lines");
    assert_eq!(
        refused,
        refuse(format!("the configuration holds more than {LINES} lines"))
    );
    let full = format!("{head}{}", "\n".repeat(LINES - 1));
    let kept = configuration(&full, "Safety").expect("a configuration at its line bound");
    assert!(kept.starts_with(head));
}

#[test]
fn a_configuration_that_prunes_the_search_or_binds_a_checked_operator_is_refused() {
    let pruning = [
        "CONSTRAINT Bound",
        "CONSTRAINTS Bound Other",
        "ACTION_CONSTRAINT Step",
        "ACTION_CONSTRAINTS Step Other",
        "VIEW Seen",
        "SYMMETRY Perms",
        "CHECK_DEADLOCK FALSE",
        "CHECK_DEADLOCK TRUE",
    ];
    for line in pruning {
        let keyword = line.split(' ').next().expect("a keyword");
        let text = format!("{DEVICE_CFG}{line}\n");
        let refused = configuration(&text, "ServedWhereWritten").expect_err("a pruned search");
        let reason = format!(
            "the configuration holds a {keyword} section, which changes the search TLC runs"
        );
        assert_eq!(refused, refuse(reason), "{line}");
    }
    let binds = |name: &str| format!("the configuration binds {name}, which the judge checks");
    let cases = [
        (
            "    ServedWhereWritten = TRUE\n",
            binds("ServedWhereWritten"),
        ),
        (
            "    ServedWhereWritten <- Safety\n",
            binds("ServedWhereWritten"),
        ),
        ("    TypeOK <- Safety\n", binds("TypeOK")),
        ("    TypeOK <- [Device] Other\n", binds("TypeOK")),
        ("    N = 1 TypeOK=TRUE\n", binds("TypeOK")),
        ("    TypeOK(x) = TRUE\n", binds("TypeOK")),
    ];
    for (binding, reason) in cases {
        let text = DEVICE_CFG.replace("CONSTANTS\n", &format!("CONSTANTS\n{binding}"));
        let refused = configuration(&text, "ServedWhereWritten").expect_err("a binding");
        assert_eq!(refused, refuse(reason), "{binding}");
    }
    for name in ["TypeOK", "ServedWhereWritten"] {
        for joint in ["/\\", "\\/", "/\\*", "\\/\\", "WF_", "SF_"] {
            let binding = format!("    N = 1 {joint} {name} <- Safety\n");
            let text = DEVICE_CFG.replace("CONSTANTS\n", &format!("CONSTANTS\n{binding}"));
            let refused = configuration(&text, "ServedWhereWritten").expect_err("a binding");
            assert_eq!(refused, refuse(binds(name)), "{binding}");
        }
    }
}

fn models_dir(root: &Path) -> PathBuf {
    let dir = root.join("tla");
    fs::create_dir_all(&dir).expect("the models' directory");
    fs::write(dir.join("Device.cfg"), DEVICE_CFG).expect("the configuration");
    dir
}

#[test]
fn the_copy_gets_the_rewritten_configuration_beside_the_models() {
    let scratch = fresh();
    let dir = models_dir(scratch.path());
    let chosen =
        Selectors::parse(&selected(DEVICE), &declaration(), DECLARATION).expect("the selectors");
    chosen
        .prepare(scratch.path())
        .expect("the rewritten configuration");
    let target = dir.join("Device.ServedWhereWritten.judge.cfg");
    let written = fs::read_to_string(&target).expect("its text");
    assert_eq!(
        written,
        configuration(DEVICE_CFG, "ServedWhereWritten").expect("the rewrite")
    );
    assert!(
        written.ends_with("INVARIANTS TypeOK ServedWhereWritten\n"),
        "{written}"
    );
    assert_eq!(
        fs::read_to_string(dir.join("Device.cfg")).expect("the original"),
        DEVICE_CFG
    );
    fs::remove_file(&target).expect("the first rewrite removed");
    fs::write(&target, "a sentinel\n").expect("a file in its place");
    let again = chosen
        .prepare(scratch.path())
        .expect_err("an existing file");
    assert_eq!(again.outcome, Outcome::ToolFailure);
    assert!(
        again.detail.contains("Device.ServedWhereWritten.judge.cfg"),
        "{}",
        again.detail
    );
    assert_eq!(
        fs::read_to_string(&target).expect("the sentinel"),
        "a sentinel\n"
    );
}

#[test]
fn a_linked_models_directory_or_configuration_is_refused() {
    let scratch = fresh();
    let chosen = device("ServedWhereWritten");
    let sibling = models_dir(&scratch.path().join("elsewhere"));
    let linked = scratch.path().join("linked");
    fs::create_dir(&linked).expect("a copy");
    symlink(&sibling, linked.join("tla")).expect("a linked tla");
    let refused = chosen.prepare(&linked).expect_err("a linked directory");
    assert_eq!(refused, refuse("the copy's tla is no directory"));
    assert!(!sibling.join(chosen.checked()).exists());
    let leaf = scratch.path().join("leaf");
    fs::create_dir_all(leaf.join("tla")).expect("a copy");
    symlink(sibling.join("Device.cfg"), leaf.join("tla/Device.cfg")).expect("a linked file");
    let refused = chosen.prepare(&leaf).expect_err("a linked configuration");
    assert_eq!(
        refused,
        refuse(
            "the copy's tla/Device.cfg is a directory, a link, a Java class or jar, or no regular \
             file"
        )
    );
    assert!(!leaf.join("tla").join(chosen.checked()).exists());
    for java in ["TLCOverrides.class", "CommunityModules.jar"] {
        let flat = scratch.path().join(java.replace('.', "-"));
        fs::write(models_dir(&flat).join(java), "java").expect("a Java file");
        let refused = chosen.prepare(&flat).expect_err("a Java file");
        let reason = format!(
            "the copy's tla/{java} is a directory, a link, a Java class or jar, or no regular file"
        );
        assert_eq!(refused, refuse(reason));
        assert!(!flat.join("tla").join(chosen.checked()).exists());
    }
    let nested = scratch.path().join("nested");
    let overrides = models_dir(&nested).join("tlc2/overrides");
    fs::create_dir_all(&overrides).expect("a package directory");
    fs::write(overrides.join("TLCOverrides.class"), "class").expect("an inert class file");
    let refused = chosen.prepare(&nested).expect_err("a nested class file");
    assert_eq!(
        refused,
        refuse(
            "the copy's tla/tlc2 is a directory, a link, a Java class or jar, or no regular file"
        )
    );
    assert!(!nested.join("tla").join(chosen.checked()).exists());
    let mutant = ledger::Mutant {
        path: "tla/Device.cfg".to_owned(),
        old: "PredecessorEnded = TRUE".to_owned(),
        new: "PredecessorEnded = FALSE".to_owned(),
    };
    let refused = crate::tree::mutate(&linked, &mutant).expect_err("a linked parent");
    assert_eq!(
        refused,
        refuse("the mutant's path tla/Device.cfg passes through a symbolic link")
    );
    assert_eq!(
        fs::read_to_string(sibling.join("Device.cfg")).expect("the sibling"),
        DEVICE_CFG
    );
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
        "Implementation-Version: 2.0\nIMPLEMENTATION-VERSION: 2.0\n",
        "implementation-version: \nImplementation-Version: 2.0\n",
        "Implementation-Version: 2.0\rimplementation-Version:2.0\r",
        "Implementation-Version:2.0\n",
        "Implementation-Version: \n",
        "Implementation-Version: 2.0\n  2026-10-06\n",
        "",
    ];
    for text in cases {
        assert_eq!(manifest_version(text), None, "{text:?}");
    }
    let kept = [
        (
            "Manifest-Version: 1.0\r\nimplementation-version: 2.0 2026-10-06\r\n\r\n",
            ("implementation-version: 2.0 2026-10-06", "2.0 2026-10-06"),
        ),
        (
            "Manifest-Version: 1.0\rImplementation-Version: 2.0\r\rName: a\rImplementation-Version: 9\r",
            ("Implementation-Version: 2.0", "2.0"),
        ),
        (
            "Implementation-Version: 2.0\r\nX-Other: y\r\n",
            ("Implementation-Version: 2.0", "2.0"),
        ),
    ];
    for (text, found) in kept {
        assert_eq!(manifest_version(text), Some(found), "{text:?}");
    }
    assert_eq!(
        extract("/jdk dir/bin/java", "/tools dir/tla2tools.jar").expect("the extraction"),
        [
            "/jdk dir/bin/java",
            "-m",
            "jdk.jartool/sun.tools.jar.Main",
            "--extract",
            "--file",
            "/tools dir/tla2tools.jar",
            "META-INF/MANIFEST.MF",
        ]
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
    let pathed = format!(
        "Parsing file /scratch/Fatal errors/java.lang.OutOfMemoryError/Device.tla{SANY_PASSED}"
    );
    sany(0, &pathed, "", "DeviceMC").expect("a parsed module under such a path");
    let missing = "SANY exited 0 without the line `Semantic processing of module DeviceMC`";
    let cases = [
        (0, SANY_SEMANTIC, "", "SANY refused DeviceMC: *** Errors: 1"),
        (
            255,
            SANY_PARSE,
            "",
            "SANY refused DeviceMC: ***Parse Error***",
        ),
        (
            1,
            SANY_PASSED,
            "",
            "SANY exited 1 on DeviceMC with no error line",
        ),
        (0, "Semantic processing of module Device\n", "", missing),
        (
            0,
            SANY_PASSED,
            "*** Errors: 1\n",
            "SANY refused DeviceMC: *** Errors: 1",
        ),
        (
            0,
            SANY_PASSED,
            "Fatal errors while parsing TLA+ spec in file Bad.tla\n",
            "SANY refused DeviceMC: Fatal errors while parsing TLA+ spec in file Bad.tla",
        ),
    ];
    for (code, out, err, reason) in cases {
        let refused = sany(code, out, err, "DeviceMC").expect_err("a refused parse");
        assert_eq!(refused, refuse(reason), "{err:?}");
    }
    let (out, err) = starved();
    let incomplete = Verdict::new(Outcome::Incomplete, "SANY ran out of Java heap memory");
    for (out, err) in [(out.as_str(), err), ("", err), (err, "")] {
        let starved = sany(1, out, err, "DeviceMC").expect_err("a starved parse");
        assert_eq!(starved, incomplete);
    }
    let handler = "Exception: java.lang.OutOfMemoryError thrown from the \
                   UncaughtExceptionHandler in thread \"main\"\n";
    for (out, err) in [(handler, ""), ("", handler)] {
        let starved = sany(1, out, err, "DeviceMC").expect_err("a starved parse");
        assert_eq!(starved, incomplete, "{out:?} {err:?}");
    }
    let stub = handler.replace("Handler in", "HandlerStub in");
    let refused = sany(1, &stub, "", "DeviceMC").expect_err("no heap exhaustion");
    assert_eq!(refused.outcome, Outcome::ToolFailure, "{}", refused.detail);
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
    verdict(code, &run(body), "", &device("ServedWhereWritten"))
}

#[test]
fn a_completed_search_over_some_states_is_credited() {
    assert_eq!(
        verdict(0, &checked(), "", &device("ServedWhereWritten")),
        Verdict::new(
            Outcome::Credited,
            "TLC checked TypeOK and ServedWhereWritten over 514544 distinct states"
        )
    );
}

#[test]
fn a_violated_conjunct_or_typeok_is_a_mismatch_naming_it() {
    assert_eq!(
        verdict(12, &violated(), "", &device("ServedWhereWritten")),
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
        verdict(12, &run(AT_INIT), "", &device("Safe")),
        Verdict::new(Outcome::Mismatch, "TLC: invariant Safe is violated")
    );
    assert_eq!(
        judged(11, DEADLOCKED),
        Verdict::new(Outcome::Mismatch, "TLC: deadlock reached")
    );
    let valued = VIOLATED.replace(
        "/\\ served = {}",
        "/\\ served = {\"java.lang.OutOfMemoryError\"}",
    );
    assert_eq!(
        judged(12, &valued),
        Verdict::new(
            Outcome::Mismatch,
            "TLC: invariant ServedWhereWritten is violated"
        )
    );
}

#[test]
fn a_search_over_no_state_is_an_unmet_witness() {
    let found = judged(0, EMPTY);
    assert_eq!(
        found,
        Verdict::new(
            Outcome::Mismatch,
            "unmet witness: TLC's search reached no distinct state"
        )
    );
    assert!(!found.detail.contains("ServedWhereWritten"));
    assert!(!found.detail.contains("TypeOK"));
}

#[test]
fn java_out_of_memory_is_incomplete() {
    let incomplete = Verdict::new(Outcome::Incomplete, "TLC ran out of Java heap memory");
    let chosen = device("ServedWhereWritten");
    let (out, err) = starved();
    assert_eq!(verdict(1, &out, err, &chosen), incomplete);
    assert_eq!(verdict(1, &out, "", &chosen), incomplete);
    assert_eq!(verdict(1, &run(""), err, &chosen), incomplete);
    assert_eq!(verdict(0, &checked(), err, &chosen), incomplete);
    let copied = format!("{OUT_OF_MEMORY}\n");
    assert_eq!(verdict(0, &checked(), &copied, &chosen), incomplete);
    let initial = "Error: Out Of Memory. There are probably too many initial states.\n";
    assert_eq!(verdict(255, &run(initial), "", &chosen), incomplete);
    let general = "The exception was a java.lang.OutOfMemoryError: Java heap space\n";
    assert_eq!(verdict(255, &run(general), "", &chosen), incomplete);
    for err in [
        "java.lang.OutOfMemoryError: Java heap space\n",
        "Caused by: java.lang.OutOfMemoryError\n",
        "Exception: java.lang.OutOfMemoryError thrown from the UncaughtExceptionHandler in thread \"main\"\n",
    ] {
        assert_eq!(verdict(255, &run(""), err, &chosen), incomplete, "{err}");
        assert_eq!(
            verdict(255, &run(err), "", &chosen),
            incomplete,
            "{err} on stdout"
        );
    }
    let stub =
        "Exception: java.lang.OutOfMemoryError thrown from the UncaughtExceptionHandlerStub\n";
    assert_ne!(verdict(255, &run(""), stub, &chosen), incomplete);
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
    let queued = CHECKED.replace(
        "The depth of",
        "2410133 states generated, 514544 distinct states found, 10 states left on queue.\n\
         The depth of",
    );
    let left = CHECKED.replace(", 0 states left on queue.", ", 10 states left on queue.");
    let impossible = CHECKED.replace("2410133 states generated", "514543 states generated");
    let grouped = CHECKED.replace("2410133 states generated", "2,410,133 states generated");
    let uncompleted = CHECKED.replace(&format!("{COMPLETED}\n"), "");
    let traced = CHECKED.replace(COMPLETED, &format!("{TRACE}\n{COMPLETED}"));
    let undefined = "Error: The invariant Gone specified in the configuration file is not \
                     defined in the specification.\n";
    let erred = format!("{CHECKED}Error: TLC threw an unexpected exception.\n");
    let ended = |body: &str| format!("{body}{COMPLETED}\n");
    let (dead_done, violated_done) = (ended(DEADLOCKED), ended(VIOLATED));
    let no_line = "TLC exited 0 with output outside its decision lines: no error line";
    let cases = [
        (
            12,
            other.as_str(),
            "TLC exited 12 with output outside its decision lines: Error: Invariant \
             SupersededNeverServed is violated.",
        ),
        (
            1,
            CHECKED,
            "TLC exited 1 with output outside its decision lines: no error line",
        ),
        (
            12,
            CHECKED,
            "TLC exited 12 with output outside its decision lines: no error line",
        ),
        (
            0,
            VIOLATED,
            "TLC exited 0 with output outside its decision lines: Error: Invariant \
             ServedWhereWritten is violated.",
        ),
        (0, twice.as_str(), no_line),
        (
            0,
            erred.as_str(),
            "TLC exited 0 with output outside its decision lines: Error: TLC threw an \
             unexpected exception.",
        ),
        (0, counted.as_str(), no_line),
        (0, queued.as_str(), no_line),
        (0, left.as_str(), no_line),
        (0, impossible.as_str(), no_line),
        (0, grouped.as_str(), no_line),
        (0, uncompleted.as_str(), no_line),
        (0, traced.as_str(), no_line),
        (0, "", no_line),
        (
            150,
            undefined,
            "TLC exited 150 with output outside its decision lines: Error: The invariant Gone",
        ),
        (
            11,
            VIOLATED,
            "TLC exited 11 with output outside its decision lines: Error: Invariant \
             ServedWhereWritten",
        ),
        (
            12,
            DEADLOCKED,
            "TLC exited 12 with output outside its decision lines: Error: Deadlock reached.",
        ),
        (
            0,
            DEADLOCKED,
            "TLC exited 0 with output outside its decision lines: Error: Deadlock reached.",
        ),
        (
            11,
            dead_done.as_str(),
            "TLC exited 11 with output outside its decision lines: Error: Deadlock reached.",
        ),
        (
            12,
            violated_done.as_str(),
            "TLC exited 12 with output outside its decision lines: Error: Invariant \
             ServedWhereWritten",
        ),
    ];
    for (code, body, reason) in cases {
        let found = judged(code, body);
        assert_eq!(found.outcome, Outcome::ToolFailure, "{body}");
        assert!(found.detail.starts_with(reason), "{}", found.detail);
    }
}

#[test]
fn an_error_line_on_standard_error_refuses_a_decided_run() {
    let chosen = device("ServedWhereWritten");
    let copied = "Error: Invariant ServedWhereWritten is violated.\n";
    for (code, out) in [(0, checked()), (12, violated())] {
        assert_eq!(
            verdict(code, &out, copied, &chosen),
            refuse(
                "TLC printed an error on standard error: Error: Invariant ServedWhereWritten is \
                 violated."
            )
        );
    }
}

const CONSTANT: &str = "Warning: The invariant TypeOK is a constant-level formula (i.e., it \
contains no variables, primes, or temporal operators) and evaluates to TRUE. To assert \
constant-level formulas in your spec, use ASSUME ConstInv. If you optionally want to give the \
assumption a name, write ASSUME YourAssumption == ConstInv instead. See \
https://explain.tlapl.us/assumptions-and-invariants for additional details.\n";

#[test]
fn a_warning_that_a_listed_invariant_is_constant_refuses_a_completed_search() {
    let chosen = device("ServedWhereWritten");
    let named = CONSTANT.replace("TypeOK", "ServedWhereWritten");
    for warning in [CONSTANT, named.as_str()] {
        let out = checked().replace(
            "Computing initial states...\n",
            &format!("{warning}Computing initial states...\n"),
        );
        for (out, err) in [(out.as_str(), ""), (checked().as_str(), warning)] {
            let found = verdict(0, out, err, &chosen);
            assert_eq!(found.outcome, Outcome::ToolFailure, "{warning}");
            assert!(
                found
                    .detail
                    .starts_with("TLC evaluated a listed invariant on no state: Warning:"),
                "{}",
                found.detail
            );
        }
    }
}

#[test]
fn a_cut_count_line_or_one_on_standard_error_refuses_a_completed_search() {
    let chosen = device("ServedWhereWritten");
    let whole = "2410133 states generated, 514544 distinct states found, 0 states left on queue.\n";
    for cut in [
        "2410133 states generated, 514544 distinct states found, 0 states left\n",
        "2410133 states generated, 514544 distinct states found, \n",
    ] {
        let out = format!("{}{cut}", checked());
        let found = verdict(0, &out, "", &chosen);
        assert_eq!(found.outcome, Outcome::ToolFailure, "{cut}");
    }
    assert_eq!(
        verdict(0, &checked(), whole, &chosen),
        refuse(format!(
            "TLC printed a count line on standard error: {}",
            whole.trim_end()
        ))
    );
}

#[test]
fn a_relative_or_argument_file_tool_path_is_refused_by_each_builder() {
    let chosen = device("ServedWhereWritten");
    let (java, jar) = ("/jdk/bin/java", "/tools/tla2tools.jar");
    for jar in ["lib/tla2tools.jar", "tla2tools.jar", "@cp"] {
        let detail = refuse(format!("{jar} is no single absolute Java class path entry"));
        assert_eq!(chosen.sany(java, jar).expect_err("a jar"), detail, "{jar}");
        assert_eq!(chosen.tlc(java, jar).expect_err("a jar"), detail, "{jar}");
        assert_eq!(extract(java, jar).expect_err("a jar"), detail, "{jar}");
    }
    for java in ["bin/java", "./java", "@java", ""] {
        let detail = refuse(format!(
            "{java:?} is no tool path: a bare name or an absolute path"
        ));
        assert_eq!(
            chosen.sany(java, jar).expect_err("a java"),
            detail,
            "{java}"
        );
        assert_eq!(chosen.tlc(java, jar).expect_err("a java"), detail, "{java}");
        assert_eq!(extract(java, jar).expect_err("a java"), detail, "{java}");
    }
    assert!(chosen.sany("java", jar).is_ok());
}
