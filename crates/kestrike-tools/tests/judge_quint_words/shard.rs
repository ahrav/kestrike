//! `shard` lists one shard's case names for the run that the environment names, `shard` and
//! `artifact` refuse an index that the run's kind does not have, and a usage fault of `shard`,
//! `judge` or `pins` prints the usage block and one line.

use kestrike_tools::json::Value;

use super::evidence::{GITHUB, HOST, runner, shard_of, text, top};
use super::observed::started;
use super::scenarios::Variables;

/// The usage block ahead of each usage fault's line.
const USAGE: &str = "usage: judge-quint [-h] [--shard SHARD] [--jdk JDK] [--java JAVA] [--node NODE]\n\
    \x20                  [--apalache APALACHE] [--quint QUINT] [--modules MODULES]\n\
    \x20                  [--evidence EVIDENCE] [--revision REVISION]\n\
    \x20                  {trees,installed,identity,judge,pins,shard,artifact,host-run,derive,model-files,\
    blocked-cases,outcomes,properties,sources}\n";

/// The registry's names in name order.
fn declared() -> Vec<String> {
    let Some(Value::Array(tests)) = runner().registry.get("tests") else {
        panic!("the registry lists no tests");
    };
    let mut names: Vec<String> = tests.iter().map(text).collect();
    names.sort_unstable();
    names
}

/// Holds the listing of each of the `count` shards of `run` to the names of `declared` whose
/// digest's last byte, modulo `count`, is the shard's index.
fn lists(run: &[(&str, &str)], count: usize) {
    let names = declared();
    for index in 0..count {
        let ended = started(top(), &["shard", "--shard", &index.to_string()], run);
        let own: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| shard_of(name, count) == index)
            .collect();
        assert!(!own.is_empty(), "shard {index}");
        assert_eq!(
            (ended.code, ended.err.as_str()),
            (Some(0), ""),
            "shard {index}"
        );
        assert_eq!(ended.out, format!("{}\n", own.join("\n")), "shard {index}");
    }
}

#[test]
fn each_shard_lists_the_registry_s_names_of_its_parity_in_name_order() {
    lists(&GITHUB, 2);
}

/// A host run's listing is the one its join holds the shard to: eight shards, each with the names
/// whose digest's last byte modulo eight is its index. A listing by the two shards of a GitHub run
/// gives shard 0 the names of four of these shards and refuses the indices from 2 on.
#[test]
fn each_shard_of_a_host_run_lists_the_registry_s_names_of_its_residue_modulo_eight() {
    lists(&HOST, 8);
}

/// An index that the run's kind does not have is refused by one line that names the index, the
/// kind and its count, at exit 2 and with nothing on standard output: the first index past a
/// GitHub run's two and past a host run's eight, and a negative one. With no run named, the
/// listing is refused as the artifact's name is, since it has no count to list by.
#[test]
fn an_index_that_the_run_s_kind_does_not_have_is_refused_with_one_line() {
    let none = "Quint shards require a GitHub run and attempt in GITHUB_RUN_ID and \
                GITHUB_RUN_ATTEMPT, or a host run's name in QUINT_HOST_RUN, which `bash \
                scripts/tool.sh judge-quint host-run` mints";
    let rows: [(Variables, &str, &str); 7] = [
        (
            &GITHUB,
            "2",
            "Quint shard 2 is none of the 2 shards of a GitHub run",
        ),
        (
            &GITHUB,
            "7",
            "Quint shard 7 is none of the 2 shards of a GitHub run",
        ),
        (
            &GITHUB,
            "-1",
            "Quint shard -1 is none of the 2 shards of a GitHub run",
        ),
        (
            &HOST,
            "8",
            "Quint shard 8 is none of the 8 shards of a host run",
        ),
        (
            &HOST,
            "-1",
            "Quint shard -1 is none of the 8 shards of a host run",
        ),
        (&[], "0", none),
        (&[], "2", none),
    ];
    let scratch = super::observed::made();
    for (run, index, line) in rows {
        for word in ["shard", "artifact"] {
            let option = format!("--shard={index}");
            let ended = started(&scratch.0, &[word, &option], run);
            assert_eq!(
                (ended.code, ended.out.as_str()),
                (Some(2), ""),
                "{word} {index} under {run:?}"
            );
            assert_eq!(
                ended.err,
                format!("judge-quint: {line}\n"),
                "{word} {index} under {run:?}"
            );
        }
    }
    assert!(
        super::observed::snapshot(&scratch.0).is_empty(),
        "a refused index writes no file"
    );
}

/// Each `--shard` of one command line is held to the run, in the order given: the first index
/// that the run's kind does not have is refused with its own line, whatever another occurrence
/// names, and where the run has each, the last names the shard. A reader that kept the last
/// occurrence alone names shard 0 for `--shard 2 --shard 0` under a GitHub run and shard 7 for
/// `--shard 8 --shard 7` under a host run.
#[test]
fn each_occurrence_of_shard_is_held_to_the_run_and_the_last_names_the_shard() {
    let refused: [(Variables, [&str; 2], &str); 5] = [
        (
            &GITHUB,
            ["2", "0"],
            "Quint shard 2 is none of the 2 shards of a GitHub run",
        ),
        (
            &GITHUB,
            ["0", "2"],
            "Quint shard 2 is none of the 2 shards of a GitHub run",
        ),
        (
            &GITHUB,
            ["7", "2"],
            "Quint shard 7 is none of the 2 shards of a GitHub run",
        ),
        (
            &HOST,
            ["8", "7"],
            "Quint shard 8 is none of the 8 shards of a host run",
        ),
        (
            &HOST,
            ["7", "8"],
            "Quint shard 8 is none of the 8 shards of a host run",
        ),
    ];
    let scratch = super::observed::made();
    for (run, [first, last], line) in refused {
        for word in ["shard", "artifact"] {
            let ended = started(&scratch.0, &[word, "--shard", first, "--shard", last], run);
            assert_eq!(
                (ended.code, ended.out.as_str()),
                (Some(2), ""),
                "{word} {first} {last} under {run:?}"
            );
            assert_eq!(
                ended.err,
                format!("judge-quint: {line}\n"),
                "{word} {first} {last} under {run:?}"
            );
        }
    }
    assert!(
        super::observed::snapshot(&scratch.0).is_empty(),
        "a refused index writes no file"
    );
    let host = HOST[0].1;
    let taken: [(Variables, usize, [&str; 2], String); 3] = [
        (&GITHUB, 2, ["0", "1"], "quint-shard-1-42-3".to_owned()),
        (&GITHUB, 2, ["1", "0"], "quint-shard-0-42-3".to_owned()),
        (&HOST, 8, ["7", "2"], format!("quint-shard-2-{host}")),
    ];
    let names = declared();
    for (run, count, [first, last], name) in taken {
        let words = ["--shard", first, "--shard", last];
        let ended = started(top(), &[&["artifact"], &words[..]].concat(), run);
        assert_eq!(
            (ended.code, ended.out, ended.err.as_str()),
            (Some(0), format!("{name}\n"), ""),
            "artifact {first} {last} under {run:?}"
        );
        let index: usize = last.parse().expect("an index");
        let own: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| shard_of(name, count) == index)
            .collect();
        let ended = started(top(), &[&["shard"], &words[..]].concat(), run);
        assert_eq!(
            (ended.code, ended.out, ended.err.as_str()),
            (Some(0), format!("{}\n", own.join("\n")), ""),
            "shard {first} {last} under {run:?}"
        );
    }
}

#[test]
fn a_usage_fault_of_shard_judge_or_pins_exits_2_with_the_usage_and_one_line() {
    let beside = "--shard selects a shard, names its artifact or records its producer identity";
    let rows: [(&[&str], &str); 7] = [
        (&["shard"], "shard needs --shard"),
        (
            &["shard", "--shard", "x"],
            "argument --shard: invalid int value: 'x'",
        ),
        (
            &["shard", "--shard", "0", "more"],
            "unrecognized arguments: more",
        ),
        (&["judge"], "judge needs its arguments; see the usage"),
        (&["pins"], "pins needs its arguments; see the usage"),
        (&["judge", "--shard", "0", "--evidence", "evidence"], beside),
        (&["pins", "--shard", "0", "--evidence", "evidence"], beside),
    ];
    let scratch = super::observed::made();
    for (args, fault) in rows {
        let ended = started(&scratch.0, args, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (Some(2), ""), "{args:?}");
        assert_eq!(
            ended.err,
            format!("{USAGE}judge-quint: error: {fault}\n"),
            "{args:?}"
        );
    }
    assert!(
        super::observed::snapshot(&scratch.0).is_empty(),
        "a usage fault writes no file"
    );
}
