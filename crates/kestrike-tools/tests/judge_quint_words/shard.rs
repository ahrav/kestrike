//! `shard` lists one shard's case names, and a usage fault of `shard`, `judge` or `pins` prints
//! the usage block and one line.

use kestrike_tools::json::Value;

use super::evidence::{runner, shard_of, text, top};
use super::observed::started;

/// The usage block ahead of each usage fault's line.
const USAGE: &str = "usage: judge-quint [-h] [--shard {0,1,2,3,4,5,6,7}] [--jdk JDK] [--java JAVA]\n\
    \x20                  [--node NODE] [--apalache APALACHE] [--quint QUINT]\n\
    \x20                  [--modules MODULES] [--evidence EVIDENCE]\n\
    \x20                  [--revision REVISION]\n\
    \x20                  {trees,installed,identity,judge,pins,shard,artifact,host-run,derive,model-files,\
    blocked-cases,outcomes,properties,sources}\n";

/// The argument selects the shard. The workflow's shard job sets `QUINT_SHARD` beside the argument it gives the
/// lane, so each index is also asked for with that variable set, once to the asked index and once to another:
/// the listing is the asked index's both times, and a tool that took the variable for the argument lists
/// another shard's names here.
#[test]
fn each_shard_lists_the_registry_s_names_of_its_residue_in_name_order() {
    let Some(Value::Array(tests)) = runner().registry.get("tests") else {
        panic!("the registry lists no tests");
    };
    let mut names: Vec<String> = tests.iter().map(text).collect();
    names.sort_unstable();
    for index in 0..8 {
        let ended = started(top(), &["shard", "--shard", &index.to_string()], &[]);
        let own: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| shard_of(name) == index)
            .collect();
        assert!(!own.is_empty(), "shard {index}");
        assert_eq!(
            (ended.code, ended.err.as_str()),
            (Some(0), ""),
            "shard {index}"
        );
        assert_eq!(ended.out, format!("{}\n", own.join("\n")), "shard {index}");
        for set in [index, (index + 1) % 8] {
            let set = set.to_string();
            let under = started(
                top(),
                &["shard", "--shard", &index.to_string()],
                &[("QUINT_SHARD", set.as_str())],
            );
            assert_eq!(
                (under.code, under.err.as_str()),
                (Some(0), ""),
                "shard {index} under QUINT_SHARD={set}"
            );
            assert_eq!(
                under.out,
                format!("{}\n", own.join("\n")),
                "shard {index} under QUINT_SHARD={set}"
            );
        }
    }
}

#[test]
fn a_usage_fault_of_shard_judge_or_pins_exits_2_with_the_usage_and_one_line() {
    let beside = "--shard selects a shard, names its artifact or records its producer identity";
    let rows: [(&[&str], &str); 8] = [
        (&["shard"], "shard needs --shard"),
        (
            &["shard", "--shard", "8"],
            "argument --shard: invalid choice: 8 (choose from 0, 1, 2, 3, 4, 5, 6, 7)",
        ),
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
