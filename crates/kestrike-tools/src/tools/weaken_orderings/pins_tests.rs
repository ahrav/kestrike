use std::ffi::OsString;

use super::{scalars, shaping, workflow_pins};
use crate::paths::tests::Scratch;

/// A pin reads bare, double-quoted or single-quoted with a comment after it, a later line of a name takes
/// its value, and only the `env` block before `jobs:` counts. A missing or empty pin of STABLE, NIGHTLY
/// or LOOM refuses with exit 2 and names it; a pin stated behind `jobs:` and a pin in an unmatched quote
/// refuse with exit 2 by the reader's own sentence, which names the pin and shows the line.
#[test]
fn workflow_pins_read_quoted_and_commented_values_and_need_the_toolchain_pins() {
    use super::super::halt::Halt;
    let scratch = Scratch::new("weaken-pins");
    let workflow = scratch.0.join(".github/workflows/agent-checks.yml");
    std::fs::create_dir_all(workflow.parent().expect("a parent")).expect("made");
    std::fs::write(
        &workflow,
        "env:\n  STABLE: \"1.99.0\" # pinned\n  NIGHTLY: nightly-2026-07-27\n  LOOM: '0.6.0'\n  LOOM: '0.7.2' # quoted\n\njobs:\n  x: {}\n  UNPINNED: 9.9.9\n",
    )
    .expect("written");
    let pins = workflow_pins(&scratch.0).expect("the pins read");
    let expected: Vec<(String, String)> = [
        ("STABLE", "1.99.0"),
        ("NIGHTLY", "nightly-2026-07-27"),
        ("LOOM", "0.7.2"),
    ]
    .iter()
    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
    .collect();
    assert_eq!(pins, expected);
    for (text, said) in [
        (
            "env:\n  NIGHTLY: nightly-2026-07-27\n  LOOM: \"0.7.2\"\n\njobs:\n",
            "names no STABLE pin",
        ),
        (
            "env:\n  NIGHTLY: nightly-2026-07-27\n  LOOM: \"0.7.2\"\n\njobs:\n  STABLE: \"1.99.0\"\n",
            "is overridden behind jobs: by the line \"  STABLE: \\\"1.99.0\\\"\", which names STABLE: ",
        ),
        (
            "env:\n  STABLE: \"\"\n  NIGHTLY: n\n  LOOM: \"0.7.2\"\n\njobs:\n",
            "names no STABLE pin",
        ),
        (
            "env:\n  STABLE: 1.99.0\n  NIGHTLY: n\n  LOOM: '0.7.2\n\njobs:\n",
            "states no LOOM in a form the reader takes: its line \"  LOOM: '0.7.2\" is neither blank, a comment nor an entry",
        ),
    ] {
        std::fs::write(&workflow, text).expect("written");
        match workflow_pins(&scratch.0) {
            Err(Halt::Stop { code, reason }) => {
                assert_eq!(code, 2, "{text:?}");
                let reason = reason.to_string();
                let named = format!("the workflow's env block {said}");
                assert!(reason.starts_with(&named), "{reason}");
            }
            other => panic!("{text:?}: {other:?}"),
        }
    }
}

/// The shaping names leave the loom lane's environment, and `CARGO_BUILD_JOBS` and other names stay.
#[test]
fn the_loom_lane_clears_each_shaping_name() {
    for (name, cleared) in [
        ("RUSTC", true),
        ("RUSTC_WRAPPER", true),
        ("RUSTFLAGS", true),
        ("CARGO_ENCODED_RUSTDOCFLAGS", true),
        ("CARGO_BUILD_TARGET", true),
        ("CARGO_BUILD_JOBS", false),
        ("CARGO_BUILD_", false),
        ("CARGO_TARGET_DIR", true),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", true),
        ("LOOM_MAX_PREEMPTIONS", true),
        ("LOOM_\n", false),
        ("RUSTC\n", true),
        ("RUSTCX", false),
        ("PATH", false),
    ] {
        assert_eq!(shaping(&OsString::from(name)), cleared, "{name:?}");
    }
}

/// The lane's environment holds one value of each name it sets, the run's own, whatever the inherited
/// environment repeats.
#[test]
fn the_lane_environment_sets_each_name_once() {
    let environ: Vec<(OsString, OsString)> =
        [("STABLE", "0.0.1"), ("PATH", "/bin"), ("STABLE", "0.0.2")]
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
    let pins = vec![("STABLE".to_owned(), "1.99.0".to_owned())];
    let env = super::lane_env(&environ, std::path::Path::new("/w"), &pins);
    let stable: Vec<&OsString> = env
        .iter()
        .filter(|(name, _)| name == "STABLE")
        .map(|(_, value)| value)
        .collect();
    assert_eq!(stable, [&OsString::from("1.99.0")]);
}

/// The lane builds at 16 codegen units with link-time optimization off, whatever values the inherited
/// environment names: the two `CARGO_PROFILE_*` variables of the lane's environment are the lane's own.
#[test]
fn the_lane_environment_holds_the_lanes_codegen_units_and_lto_setting_alone() {
    let environ: Vec<(OsString, OsString)> = [
        ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1"),
        ("CARGO_PROFILE_RELEASE_LTO", "fat"),
        ("CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS", "false"),
    ]
    .iter()
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .collect();
    let env = super::lane_env(&environ, std::path::Path::new("/w"), &Vec::new());
    let profile: Vec<(&str, &str)> = env
        .iter()
        .filter_map(|(name, value)| Some((name.to_str()?, value.to_str()?)))
        .filter(|(name, _)| name.starts_with("CARGO_PROFILE_"))
        .collect();
    assert_eq!(
        profile,
        [
            ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
            ("CARGO_PROFILE_RELEASE_LTO", "false")
        ]
    );
}

/// A pin is read in the workflow's top-level `env` mapping alone: the lines behind the key
/// `env:` at column 0, up to the next line that holds anything but a comment at column 0, with
/// the mapping's blank lines and comments passed over and the last entry of a name taken. A
/// line in a pin's form outside the mapping, here in the block of a `run-name`, neither
/// supplies a pin the mapping lacks nor takes the place of one it states, ahead of the mapping
/// or behind it, and behind a carriage return as behind a line feed. A workflow with no such
/// mapping ahead of its jobs states no pin.
#[test]
fn a_pin_is_read_in_the_top_level_env_mapping_alone() {
    let pins = |stated: &[(&str, &str)]| -> Vec<(String, String)> {
        let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        stated.iter().map(owned).collect()
    };
    let planted = "run-name: |\n  DPDK_COMMIT: previous\n  SPDK_COMMIT: planted\n";
    let stated = "env:\n  DPDK_COMMIT: real\n";
    let real = pins(&[("DPDK_COMMIT", "real")]);
    let ahead = format!("name: checks\n{planted}{stated}\njobs:\n  x: {{}}\n");
    assert_eq!(scalars(&ahead), Ok(real.clone()));
    let behind = format!("name: checks\n{stated}{planted}\njobs:\n  x: {{}}\n");
    assert_eq!(scalars(&behind), Ok(real.clone()));
    let returned = format!("env:\n  DPDK_COMMIT: real # held\r{planted}\njobs:\n");
    assert_eq!(scalars(&returned), Ok(real));

    let spread = "env: # the pins\n  STABLE: \"1.0.0\"\n\n# a comment at column 0\n  # and one inside\n  NIGHTLY: nightly\n  STABLE: \"1.99.0\"\non:\n  NIGHTLY: other\njobs:\n";
    assert_eq!(
        scalars(spread),
        Ok(pins(&[("STABLE", "1.99.0"), ("NIGHTLY", "nightly")]))
    );
    for none in [
        "on:\n  STABLE: \"1.99.0\"\njobs:\n",
        "environment:\n  STABLE: \"1.99.0\"\njobs:\n",
        "env:#pins\n  STABLE: \"1.99.0\"\njobs:\n",
        " env:\n  STABLE: \"1.99.0\"\njobs:\n",
    ] {
        assert_eq!(scalars(none), Ok(pins(&[])), "{none:?}");
    }
}

/// A bare value that YAML's core schema reads as a null, a boolean or a number is refused by
/// the name of its line, in words that ask for quotes: the hosted workflow reads such a value
/// by its type, so `25.10` is no text `25.10` to it. The same value in quotes is its text, and
/// so is a bare value that the schema reads as text: a version of three parts, a commit's id
/// with a letter, a word that only an older schema reads as a boolean, and a form one
/// character short of a number's. A typed line outside the `env` mapping is none the reader
/// reads. The checkout's own workflow states no value that the reader refuses, and the tool's
/// reading of a copy's pins ends with exit 2 on the reader's refusal.
#[test]
fn a_bare_value_that_yaml_reads_as_no_text_is_refused_by_name_and_asks_for_quotes() {
    let stated =
        |value: &str| format!("env:\n  STABLE: \"1.99.0\"\n  SPDK_VERSION: {value}\njobs:\n");
    for typed in [
        "25.10", "25", "-1", "+3", "0o17", "0x1F", "1e3", "2.5E-3", ".5", "5.", "-.inf", ".Inf",
        ".NaN", "true", "False", "TRUE", "null", "Null", "~",
    ] {
        let refused = scalars(&stated(typed)).expect_err(typed);
        let named = format!("states SPDK_VERSION as the bare value {typed}, which YAML reads as");
        assert!(refused.starts_with(&named), "{typed}: {refused}");
        assert!(
            refused.ends_with(": write it in quotes"),
            "{typed}: {refused}"
        );
        assert_eq!(
            scalars(&stated(&format!("{typed} # a comment"))),
            Err(refused)
        );
        for quoted in [format!("\"{typed}\""), format!("'{typed}'")] {
            let read = scalars(&stated(&quoted)).expect("a quoted value is a text");
            assert_eq!(read[1], ("SPDK_VERSION".to_owned(), typed.to_owned()));
        }
    }
    for text in [
        "25.10.1",
        "1.99.0",
        "nightly-2026-07-27",
        "44b23be7c35469bc0aba4b942c08c935125e2315",
        "v25.10",
        "yes",
        "n",
        "tRUE",
        "nan",
        "inf",
        "0x",
        "0o8",
        "1e",
        "1_000",
    ] {
        let read = scalars(&stated(text)).expect("a bare text passes");
        assert_eq!(read[1], ("SPDK_VERSION".to_owned(), text.to_owned()));
    }
    let outside = "run-name: |\n  SPDK_VERSION: 25.10\nenv:\n  SPDK_VERSION: \"25.10\"\non:\n  SPDK_VERSION: 25.10\njobs:\n";
    let read = scalars(outside).expect("a typed line outside the mapping is not read");
    assert_eq!(read, [("SPDK_VERSION".to_owned(), "25.10".to_owned())]);
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    workflow_pins(&top).expect("the checkout's workflow states each bare value as a text");
    let scratch = Scratch::new("weaken-pins-typed");
    let workflow = scratch.0.join(".github/workflows/agent-checks.yml");
    std::fs::create_dir_all(workflow.parent().expect("a parent")).expect("made");
    let typed = "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: nightly\n  LOOM: 0.7\n\njobs:\n";
    std::fs::write(&workflow, typed).expect("written");
    match workflow_pins(&scratch.0) {
        Err(super::super::halt::Halt::Stop { code, reason }) => {
            let reason = reason.to_string();
            let named = "the workflow's env block states LOOM as the bare value 0.7, which";
            assert!(code == 2 && reason.starts_with(named), "{code}: {reason}");
        }
        other => panic!("{other:?}"),
    }
}

/// `taken` is each of `texts` that the reader takes, with what it reads of it: the inputs of
/// a case that the reader must refuse, so that a failure names every one that passes.
fn taken(texts: &[&str]) -> Vec<String> {
    let read = |text: &&str| Some(format!("{text:?} reads as {:?}", scalars(text).ok()?));
    texts.iter().filter_map(read).collect()
}

/// A line of the `env` mapping that is neither blank, a comment nor an entry at two spaces is
/// refused by the line, and by the name it holds at two spaces where it holds one, so that no
/// line the reader takes as an entry is a part of a value
/// that YAML reads otherwise: a mapping indented by one space whose block-valued `NOTE` holds
/// a line in a pin's form at two spaces, where YAML reads the entry at one space; a quoted
/// value that goes on at the key's indentation in a pin's form; a bare value with a `#` and
/// no blank ahead of it, which is a part of the value to YAML and no comment; and a
/// double-quoted value with a backslash, whose escape YAML decodes. The same refusal takes a
/// name in lower case, a value of two words, a value behind two spaces and an empty value,
/// which the reader takes in no form. A blank line, a comment at any indentation, a comment
/// behind a blank and a single-quoted value with a backslash stay, and the checkout's own
/// workflow is read.
#[test]
fn a_line_of_the_env_mapping_that_is_no_entry_at_two_spaces_is_refused_by_the_line() {
    let planted = [
        (
            "env:\n NOTE: |\n  STABLE: fake\n STABLE: \"1.90.0\"\njobs:\n",
            " NOTE: |",
        ),
        (
            "env:\n  STABLE: \"1.90.0\"\n  NOTE: \"a\n  STABLE: fake\n  b\"\njobs:\n",
            "  NOTE: \"a",
        ),
        ("env:\n  STABLE: 1.99.0#x\njobs:\n", "  STABLE: 1.99.0#x"),
        (
            "env:\n  STABLE: \"1.99.0\"#x\njobs:\n",
            "  STABLE: \"1.99.0\"#x",
        ),
        (
            "env:\n  STABLE: \"1.99\\x2e0\"\njobs:\n",
            "  STABLE: \"1.99\\x2e0\"",
        ),
        (
            "env:\n  STABLE: \"1.99.0\"\n  lower: x\njobs:\n",
            "  lower: x",
        ),
        (
            "env:\n  STABLE: 1.99.0 of a fork\njobs:\n",
            "  STABLE: 1.99.0 of a fork",
        ),
        ("env:\n  STABLE:  1.99.0\njobs:\n", "  STABLE:  1.99.0"),
        ("env:\n  STABLE:\n    1.99.0\njobs:\n", "  STABLE:"),
        ("env:\n  STABLE: '1.99.0\njobs:\n", "  STABLE: '1.99.0"),
        (
            "env:\n    STABLE: \"1.99.0\"\njobs:\n",
            "    STABLE: \"1.99.0\"",
        ),
        (
            "env:\n\tSTABLE: \"1.99.0\"\njobs:\n",
            "\tSTABLE: \"1.99.0\"",
        ),
    ];
    let texts = planted.map(|(text, _)| text);
    assert_eq!(taken(&texts), Vec::<String>::new());
    // The name by which each refusal opens: the line's own where it holds one and its colon
    // at two spaces, and none for a line at another indentation or with a name in lower case.
    let names = [
        "", "NOTE", "STABLE", "STABLE", "STABLE", "", "STABLE", "STABLE", "STABLE", "STABLE", "",
        "",
    ];
    for ((text, line), name) in planted.into_iter().zip(names) {
        let refused = scalars(text).expect_err(text);
        let opening = match name {
            "" => format!("holds the line {line:?}, which is neither blank, a comment nor"),
            name => format!(
                "states no {name} in a form the reader takes: its line {line:?} is neither blank, a comment nor"
            ),
        };
        assert!(refused.starts_with(&opening), "{text:?}: {refused}");
    }
    let kept = "env:\n\n  # a comment\n# another\n \t \n  STABLE: \"1.99.0\" # behind a blank\n  NIGHTLY: nightly\t#\n  LOOM: 'a\\b'\njobs:\n";
    let read = scalars(kept).expect("each line is blank, a comment or an entry");
    let values: Vec<&str> = read.iter().map(|(_, value)| value.as_str()).collect();
    assert_eq!(values, ["1.99.0", "nightly", "a\\b"]);
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = std::fs::read_to_string(top.join(".github/workflows/agent-checks.yml"));
    let own = scalars(&own.expect("the checkout's workflow reads")).expect("it is read");
    assert!(own.iter().any(|(name, _)| name == "STABLE"), "{own:?}");
}

/// A bare value that opens with a character by which YAML reads another node than the text
/// written is refused by the name of its line, in words that ask for quotes: the bar and the
/// greater-than sign of a block, whose text stands on the lines below, the asterisk of an
/// alias, the ampersand of an anchor and the exclamation mark of a tag. The same value in
/// quotes is its text, and so is a bare value that holds such a character behind its first.
#[test]
fn a_bare_value_that_opens_with_a_yaml_indicator_is_refused_by_name_and_asks_for_quotes() {
    let stated = |value: &str| format!("env:\n  STABLE: {value}\njobs:\n");
    let marked = ["|", ">-", "|2", "*v", "&a", "!!str", "!"];
    let texts = marked.map(stated);
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    assert_eq!(taken(&texts), Vec::<String>::new());
    let block = "env:\n  STABLE: |\n    1.90.0\njobs:\n";
    assert_eq!(taken(&[block]), Vec::<String>::new());
    for value in marked {
        let refused = scalars(&stated(value)).expect_err(value);
        let named = format!("states STABLE as the bare value {value}, which YAML reads by its");
        assert!(refused.starts_with(&named), "{value}: {refused}");
        assert!(refused.ends_with(": write it in quotes"), "{refused}");
        let quoted = scalars(&stated(&format!("\"{value}\""))).expect("a quoted text");
        assert_eq!(quoted, [("STABLE".to_owned(), value.to_owned())]);
    }
    assert!(
        scalars(block)
            .expect_err("a block")
            .starts_with("states STABLE as the bare value |, ")
    );
    for text in ["a|b", "a>b", "a*", "a&b", "a!"] {
        let read = scalars(&stated(text)).expect("a bare text passes");
        assert_eq!(read, [("STABLE".to_owned(), text.to_owned())]);
    }
}

/// A pin that a line behind `jobs:` states again is refused by the name and the line: a job
/// or a step whose `env` mapping sets the name runs under that value, and the reader would
/// hand on the top-level one. So is `RUSTUP_TOOLCHAIN`, under which rustup starts another
/// toolchain than `STABLE` names, in every form but the one that hands the job the
/// workflow's own `STABLE`. The name is found as a key in a block mapping, in a flow mapping
/// and in quotes, and in quotes also with no blank behind its colon, as a flow mapping of
/// JSON's form writes a key, and as an explicit key, behind a `?` at its line's start, whose
/// value stands on the next line. A name that is no pin, a pin's name inside a longer name or behind a `$`,
/// a bare name's colon with no blank behind it, as a shell's default, and a comment's line are none; the
/// checkout's own workflow, whose steps set `CARGO_BUILD_JOBS` and `RUSTUP_TOOLCHAIN` as its
/// `STABLE`, is read. The jobs open at the key `jobs` with its colon, with blanks between the
/// two as with none.
#[test]
fn a_pin_stated_again_behind_the_jobs_is_refused_by_its_name_and_line() {
    let behind = |line: &str| {
        format!(
            "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: nightly\njobs:\n  workspace:\n    steps:\n      - run: x\n{line}\n"
        )
    };
    let set = [
        (
            "    env:\n      STABLE: \"1.80.0\"",
            "STABLE",
            "      STABLE: \"1.80.0\"",
        ),
        (
            "        env:\n          NIGHTLY: other",
            "NIGHTLY",
            "          NIGHTLY: other",
        ),
        (
            "        env: { LOOM: \"0.1\" }",
            "LOOM",
            "        env: { LOOM: \"0.1\" }",
        ),
        (
            "        env: {\"KANI\": x}",
            "KANI",
            "        env: {\"KANI\": x}",
        ),
        (
            "        env: {\"STABLE\":\"1.80.0\"}",
            "STABLE",
            "        env: {\"STABLE\":\"1.80.0\"}",
        ),
        (
            "        env: {'NIGHTLY':other, A: b}",
            "NIGHTLY",
            "        env: {'NIGHTLY':other, A: b}",
        ),
        (
            "        env:\n          ? STABLE\n          : \"1.80.0\"",
            "STABLE",
            "          ? STABLE",
        ),
        (
            "        env:\n          ? 'NIGHTLY' # the key\n          : other",
            "NIGHTLY",
            "          ? 'NIGHTLY' # the key",
        ),
        (
            "        env:\n          'LLVM' : x",
            "LLVM",
            "          'LLVM' : x",
        ),
        (
            "        env:\n          SPDK_VERSION:",
            "SPDK_VERSION",
            "          SPDK_VERSION:",
        ),
        (
            "        env:\n          RUSTUP_TOOLCHAIN: 1.80.0",
            "RUSTUP_TOOLCHAIN",
            "          RUSTUP_TOOLCHAIN: 1.80.0",
        ),
        (
            "        env:\n          RUSTUP_TOOLCHAIN: ${{ env.NIGHTLY }}",
            "RUSTUP_TOOLCHAIN",
            "          RUSTUP_TOOLCHAIN: ${{ env.NIGHTLY }}",
        ),
    ];
    let texts = set.map(|(line, ..)| behind(line));
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    assert_eq!(taken(&texts), Vec::<String>::new());
    for (line, name, shown) in set {
        let refused = scalars(&behind(line)).expect_err(line);
        let named =
            format!("is overridden behind jobs: by the line {shown:?}, which names {name}: ");
        assert!(refused.starts_with(&named), "{line:?}: {refused}");
    }
    let native = ["SPDK_VERSION", "DPDK_VERSION", "SPDK_COMMIT", "DPDK_COMMIT"];
    for name in super::PINS.iter().chain(&native) {
        let refused = scalars(&behind(&format!("      {name}: x"))).expect_err(name);
        assert!(
            refused.contains(&format!(", which names {name}: ")),
            "{refused}"
        );
    }
    let top = [("STABLE", "1.99.0"), ("NIGHTLY", "nightly")];
    let top: Vec<(String, String)> = top.map(|(name, value)| (name.into(), value.into())).into();
    for line in [
        "        env:\n          CARGO_BUILD_JOBS: \"2\"",
        "        env:\n          RUSTUP_TOOLCHAIN: ${{ env.STABLE }}",
        "        env:\n          MY_STABLE: x\n          STABLE_TOO: y",
        "        env:\n          ? MY_STABLE\n          : x\n          ? STABLE_TOO\n          : y",
        "      # STABLE: a comment of the job\n        # NIGHTLY: one of a step",
        "        run: rustup toolchain install \"$STABLE\" \"${NIGHTLY:-none}\" $STABLE: x",
    ] {
        assert_eq!(scalars(&behind(line)), Ok(top.clone()), "{line:?}");
    }
    let returned = behind("      STABLE: x").replace('\n', "\r");
    assert!(
        scalars(&returned).is_err(),
        "a carriage return ends a line as a line feed does"
    );
    let spaced = behind("      STABLE: x").replace("\njobs:", "\njobs \t:");
    let refused =
        scalars(&spaced).expect_err("the jobs behind a key with blanks ahead of its colon");
    assert!(refused.contains(", which names STABLE: "), "{refused}");
    let other = behind("      STABLE: x").replace("\njobs:", "\njobsite:");
    assert_eq!(scalars(&other), Ok(top.clone()), "a longer key than jobs");
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = std::fs::read_to_string(top.join(".github/workflows/agent-checks.yml"));
    let own = own.expect("the checkout's workflow reads");
    let (_, jobs) = own.split_once("\njobs:").expect("it states its jobs");
    for set in [
        "\n          RUSTUP_TOOLCHAIN: ${{ env.STABLE }}\n",
        "\n          CARGO_BUILD_JOBS: ",
    ] {
        assert!(jobs.contains(set), "a step of the checkout's sets {set:?}");
    }
    scalars(&own).expect("the checkout's workflow is read");
}
