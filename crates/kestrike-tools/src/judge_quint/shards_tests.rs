use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::cases::Reads;
use super::derive_tests::{
    Built, GITHUB, HOSTED, Made, Variables, host_joined, joined, run_of, shard_of,
};
use super::models::{model_digests, model_files};
use super::readers::read_json;
use super::registry::{Pinned, shard_cases};
use super::run::Run;
use super::shards::{Selection, joined_by, judge_shards, shard_manifest, shard_pins};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::text::Text;

const SHARDS: [&str; 2] = ["quint-shard-0-42-3", "quint-shard-1-42-3"];
/// The names that a join of the host run asks under `shards`: one for each of its eight shards.
const HOST_SHARDS: [&str; 8] = [
    "quint-shard-0-host-20261204T112307Z-9f2c61ab",
    "quint-shard-1-host-20261204T112307Z-9f2c61ab",
    "quint-shard-2-host-20261204T112307Z-9f2c61ab",
    "quint-shard-3-host-20261204T112307Z-9f2c61ab",
    "quint-shard-4-host-20261204T112307Z-9f2c61ab",
    "quint-shard-5-host-20261204T112307Z-9f2c61ab",
    "quint-shard-6-host-20261204T112307Z-9f2c61ab",
    "quint-shard-7-host-20261204T112307Z-9f2c61ab",
];
const INPUTS: [&str; 5] = [
    "identity.json",
    "quint.argv",
    "quint.exit",
    "quint.txt",
    "results.json",
];

struct Join {
    built: Built,
    variables: Variables,
    run: Run,
}

impl Join {
    fn new() -> Self {
        Self {
            built: joined(GITHUB),
            variables: GITHUB,
            run: run_of(GITHUB),
        }
    }

    /// A join of the host run that holds each of its eight shards.
    fn host() -> Self {
        Self {
            built: host_joined(),
            variables: HOSTED,
            run: run_of(HOSTED),
        }
    }

    /// A join of the host run that holds its shards 0 and 1 alone, the two that a host run had.
    fn host_of_two() -> Self {
        Self {
            built: joined(HOSTED),
            variables: HOSTED,
            run: run_of(HOSTED),
        }
    }

    fn evidence(&self) -> PathBuf {
        self.built.scratch.0.join("evidence")
    }

    fn shard(&self, index: usize) -> PathBuf {
        let name = shard_of(index, self.variables);
        self.evidence().join("shards").join(name)
    }

    fn judged(&self, select: Option<Selection<'_>>) -> (Result<Object, Error>, Object, Reads) {
        let top = self.built.scratch.0.join("top");
        let (registry, digest) =
            read_json(&top, Path::new("verification/quint/expected.json")).expect("the registry");
        let files = model_files(&top, &self.built.environ).expect("the listing");
        let models = model_digests(&top, &files).digests();
        let cases = self.built.cases();
        let revision = Text::from("f".repeat(40));
        let (mut manifest, mut reads) = (Object::new(), Reads::new());
        let view = Made::default();
        let found = match select {
            None => judge_shards(
                &view,
                (&registry, &digest),
                &self.evidence(),
                Some(&revision),
                Ok(&cases),
                Pinned::Checked,
                &self.run,
                &models,
                &self.built.scratch.0,
                &mut reads,
                &mut manifest,
            ),
            Some(select) => joined_by(
                &view,
                (&registry, &digest),
                &self.evidence(),
                Some(&revision),
                Ok(&cases),
                Pinned::Checked,
                &self.run,
                &models,
                &self.built.scratch.0,
                &mut reads,
                &mut manifest,
                select,
            ),
        };
        (found, manifest, reads)
    }
}

fn refusal(found: &Result<Object, Error>) -> (Code, &str, &str) {
    match found {
        Err(Error::Refusal(refusal)) => (refusal.code(), refusal.reason(), refusal.completion()),
        other => panic!("{other:?} is no refusal"),
    }
}

fn keys(object: &Object) -> Vec<String> {
    object.iter().map(|(key, _)| key.to_string()).collect()
}

const PRECISELY: &str = "Quint needs precisely this attempt's shard artifacts: \
                         ['quint-shard-0-42-3', 'quint-shard-1-42-3']";
const HOST_PRECISELY: &str = "Quint needs precisely this attempt's shard artifacts: \
                              ['quint-shard-0-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-1-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-2-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-3-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-4-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-5-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-6-host-20261204T112307Z-9f2c61ab', \
                              'quint-shard-7-host-20261204T112307Z-9f2c61ab']";

fn linked(path: &Path, kept: &Path) {
    fs::rename(path, kept).expect("the entry moves");
    symlink(kept, path).expect("the link is made");
}

#[test]
fn a_credited_join_binds_both_shards_in_index_order_with_each_files_digest() {
    let join = Join::new();
    let (found, manifest, reads) = join.judged(None);
    let outcomes = found.expect("the join credits");
    assert_eq!(keys(&outcomes), ["made-b", "made-a", "made-t"]);
    assert_eq!(keys(&manifest), SHARDS);
    for (index, name) in SHARDS.iter().enumerate() {
        let Some(Value::Object(entry)) = manifest.get(name) else {
            panic!("no entry for {name}");
        };
        assert_eq!(keys(entry), ["inputs", "case_logs_sha256", "cases"]);
        let Some(Value::Object(inputs)) = entry.get("inputs") else {
            panic!("no inputs for {name}");
        };
        assert_eq!(keys(inputs), INPUTS);
        for input in INPUTS {
            let bytes = &join.built.written[&format!("evidence/shards/{name}/{input}")];
            let digest = crate::python::hexdigest(bytes);
            assert_eq!(
                inputs.get(input),
                Some(&Value::String(digest.as_str().into()))
            );
            let below = Path::new("shards").join(name).join(input);
            assert_eq!(
                reads.digest(&below),
                Some(digest.as_str()),
                "{name}/{input}"
            );
        }
        let count = if index == 0 { "1" } else { "2" };
        assert_eq!(json::line(entry.get("cases").unwrap()), count);
    }
}

#[test]
fn a_directory_of_shards_off_the_two_names_is_incomplete_ahead_of_the_registry() {
    type Change = fn(&Join);
    let changes: [Change; 5] = [
        |join| fs::remove_dir_all(join.shard(1)).expect("the shard is removed"),
        |join| fs::create_dir(join.evidence().join("shards/extra")).expect("a third entry"),
        |join| {
            let other = join.evidence().join("shards/quint-shard-1-42-2");
            fs::rename(join.shard(1), other).expect("the shard is renamed");
        },
        |join| {
            let other = join.evidence().join("shards/quint-shard-1-41-3");
            fs::rename(join.shard(1), other).expect("the shard is renamed");
        },
        // The six further shards of a host run, under the GitHub run's own name.
        |join| {
            for index in 2..8 {
                copied(&join.shard(1), &join.shard(index));
            }
        },
    ];
    for change in changes {
        let join = Join::new();
        let registry = join
            .built
            .scratch
            .0
            .join("top/verification/quint/expected.json");
        fs::write(&registry, "{\"tests\": []}").expect("the registry declares no case");
        let (control, _, _) = join.judged(None);
        assert_eq!(refusal(&control).0, Code::ToolFailure);
        assert!(refusal(&control).1.starts_with("the declaration names"));
        change(&join);
        let (found, manifest, _) = join.judged(None);
        assert_eq!(refusal(&found), (Code::Incomplete, PRECISELY, "exhausted"));
        assert!(manifest.is_empty());
    }
}

/// A revision that the join's judged one, forty `f`, is not.
const EARLIER: &str = "1111111111111111111111111111111111111111";

/// A host run's join credits its eight shards, each under the name of its index and with the one
/// case of its index, and binds them in index order.
#[test]
fn a_credited_host_join_binds_its_eight_shards_in_index_order() {
    let join = Join::host();
    let (found, manifest, _) = join.judged(None);
    let outcomes = found.expect("the join credits");
    let cases = [
        "made-h", "made-f", "made-b", "made-e", "made-c", "made-a", "made-k", "made-t",
    ];
    assert_eq!(keys(&outcomes), cases);
    assert_eq!(keys(&manifest), HOST_SHARDS);
    for name in HOST_SHARDS {
        let Some(Value::Object(entry)) = manifest.get(name) else {
            panic!("no entry for {name}");
        };
        assert_eq!(json::line(entry.get("cases").unwrap()), "1", "{name}");
    }
}

/// A join holds the shards of its own run's kind. A host run's join that holds the two
/// directories a host run had, one that lacks one of its eight, and one with a ninth entry are
/// each incomplete, by the eight names, with no shard judged. The walk that holds such a join's
/// results to the judged revision reads through sixteen entries: the eight shards and eight
/// more end as incomplete, and a ninth more as a tool failure.
#[test]
fn a_host_join_off_its_eight_names_is_incomplete() {
    let stands = (Code::Incomplete, HOST_PRECISELY, "exhausted");
    let two = Join::host_of_two();
    let (found, manifest, _) = two.judged(None);
    assert_eq!(
        refusal(&found),
        stands,
        "the two directories of shards 0 and 1"
    );
    assert!(manifest.is_empty());
    for index in 0..8 {
        let join = Join::host();
        fs::remove_dir_all(join.shard(index)).expect("the shard is removed");
        let (found, manifest, _) = join.judged(None);
        assert_eq!(refusal(&found), stands, "without shard {index}");
        assert!(manifest.is_empty(), "without shard {index}");
    }
    let over = (
        Code::ToolFailure,
        "Quint's shards directory holds more than 16 entries",
        "tool failure",
    );
    for (entries, ends) in [(1, stands), (8, stands), (9, over)] {
        let join = Join::host();
        for entry in 0..entries {
            let extra = join.evidence().join(format!("shards/extra-{entry}"));
            fs::create_dir(extra).expect("a further entry");
        }
        let (found, _, _) = join.judged(None);
        assert_eq!(refusal(&found), ends, "{entries} entries beside the shards");
    }
}

/// A case that two of a host run's eight shards hold ends the join as a tool failure at the
/// second of them, with the entries of the shards ahead of it. The fault is injected: shard 5
/// holds a copy of shard 2's evidence under its own index, and the case gives the join a
/// selection of its own that hands shard 5 the case of shard 2. Under the lane's selection the
/// same evidence ends earlier, at shard 5's command, which the control ahead of the injected
/// selection shows, so this case holds the guard against an overlap alone and no road by which
/// a producer reaches it.
#[test]
fn a_case_judged_in_two_of_a_host_run_s_shards_is_a_tool_failure() {
    let join = Join::host();
    fs::remove_dir_all(join.shard(5)).expect("shard 5 is removed");
    copied(&join.shard(2), &join.shard(5));
    rewritten(&join.shard(5).join("identity.json"), |record| {
        let Some(Value::Object(marker)) = record.get_mut("shard") else {
            panic!("the record holds no shard");
        };
        marker.insert("index", Value::Integer(5u64.into()));
    });
    let (control, manifest, _) = join.judged(None);
    assert_eq!(
        refusal(&control),
        (
            Code::ToolFailure,
            "the lane's runner command differs from its declared Quint argv",
            "tool failure"
        ),
        "under the lane's selection"
    );
    assert_eq!(keys(&manifest), HOST_SHARDS[..5]);
    let (found, manifest, _) = join.judged(Some(&|cases, index| match index {
        5 => shard_cases(cases, &join.run, 2),
        _ => shard_cases(cases, &join.run, index),
    }));
    assert_eq!(
        refusal(&found),
        (
            Code::ToolFailure,
            "Quint shard results overlap",
            "tool failure"
        )
    );
    assert_eq!(keys(&manifest), HOST_SHARDS[..5]);
}

/// A case that none of a host run's eight shards holds leaves the join incomplete behind its
/// last shard. The fault is injected: shard 6 ran no case, and the case gives the join a
/// selection of its own that hands shard 6 none, so its case `made-k` stands in no shard. Under
/// the lane's selection the same evidence ends earlier, at shard 6's command, which the control
/// ahead of the injected selection shows, so this case holds the guard of the coverage alone
/// and no road by which a producer reaches it.
#[test]
fn a_case_that_none_of_a_host_run_s_shards_holds_is_incomplete() {
    let join = Join::host();
    let argv = join.shard(6).join("quint.argv");
    let lines: Vec<String> = fs::read_to_string(&argv)
        .expect("the command reads")
        .lines()
        .take(9)
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(&argv, lines.concat()).expect("the command is written");
    rewritten(&join.shard(6).join("results.json"), |results| {
        results.insert("results", Value::Array(Vec::new()));
    });
    let (control, manifest, _) = join.judged(None);
    assert_eq!(
        refusal(&control),
        (
            Code::ToolFailure,
            "the lane's runner command differs from its declared Quint argv",
            "tool failure"
        ),
        "under the lane's selection"
    );
    assert_eq!(keys(&manifest), HOST_SHARDS[..6]);
    let (found, manifest, _) = join.judged(Some(&|cases, index| match index {
        6 => Ok(Vec::new()),
        _ => shard_cases(cases, &join.run, index),
    }));
    assert_eq!(
        refusal(&found),
        (
            Code::Incomplete,
            "Quint shard cases do not cover the declaration",
            "exhausted"
        )
    );
    assert_eq!(keys(&manifest), HOST_SHARDS);
}

/// A host join that its first shard ends, by a case it refused or as a run that its deadline
/// cut, is held to its own run by the results of its last shard, which the judgment did not
/// reach. Each row first ends as its refusal, with the results of every shard behind the first
/// as their run made them. Then the results of shard 7 alone state another host run's name, or
/// a start one second behind the window of the join's run, and the join ends as the tool
/// failure that names shard 7, with the read of that shard's results among the join's reads. A
/// start at the window's last second keeps the row's first ending. A walk that knew the names
/// of the shards 0 and 1 alone would hold shard 7's results to the revision and keep the first
/// ending in each row.
#[test]
fn a_host_join_that_its_first_shard_ends_is_held_to_its_run_by_its_last_shard_s_results() {
    let interrupted = "the run was interrupted (exit 124)";
    let refused = "the runner exited 1: it refused made-h by its outcome: its outcome";
    let fails = |join: &Join| {
        fs::write(join.shard(0).join("quint.exit"), "1\n").expect("the exit is written");
        rewritten(&join.shard(0).join("results.json"), |results| {
            let failure = r#"{"case": "made-h", "reason": "its outcome"}"#;
            let failure = json::parse_unique(failure).expect("a failure");
            results.insert("failure", failure);
        });
    };
    let stops = |join: &Join| {
        fs::write(join.shard(0).join("quint.exit"), "124\n").expect("the exit is written");
    };
    let other_host = |results: &mut Object| {
        let Some(Value::Object(host)) = results.get_mut("host") else {
            panic!("the results name their host run");
        };
        let name = "host-20261204T112307Z-00000000";
        host.insert("QUINT_HOST_RUN", Value::String(name.into()));
    };
    // The name states 11:23:07 on 4 December 2026. The runner's 600 minutes and the clock slack
    // of 5 behind that second end at 21:28:07.
    let last = "2026-12-04T21:28:07+00:00";
    let late = "2026-12-04T21:28:08+00:00";
    let outside = format!(
        "Quint shard 7's runner started at {late}, outside the 600 minutes behind the second \
         its run's name host-20261204T112307Z-9f2c61ab states and the 5-minute clock slack"
    );
    type Ends<'a> = &'a dyn Fn(&Join);
    let rows: [(&str, Ends<'_>, (Code, &str, &str)); 2] = [
        (
            "the first shard refused a case",
            &fails,
            (Code::Mismatch, refused, "completed"),
        ),
        (
            "the first shard's run was cut",
            &stops,
            (Code::Incomplete, interrupted, "timeout"),
        ),
    ];
    let read = Path::new("shards")
        .join(HOST_SHARDS[7])
        .join("results.json");
    for (shows, ends, stands) in rows {
        let join = Join::host();
        ends(&join);
        let (control, _, _) = join.judged(None);
        assert_eq!(refusal(&control), stands, "{shows}");
        let results = join.shard(7).join("results.json");
        rewritten(&results, |results| {
            results.insert("date", Value::String(last.into()));
        });
        let (found, _, reads) = join.judged(None);
        assert_eq!(refusal(&found), stands, "{shows}: the window's last second");
        assert!(reads.digest(&read).is_some(), "{shows}: the read");
        rewritten(&results, |results| {
            results.insert("date", Value::String(late.into()));
        });
        let (found, manifest, reads) = join.judged(None);
        let ended = (Code::ToolFailure, outside.as_str(), "tool failure");
        assert_eq!(
            refusal(&found),
            ended,
            "{shows}: a start outside the window"
        );
        assert!(manifest.is_empty(), "{shows}: {manifest:?}");
        assert!(reads.digest(&read).is_some(), "{shows}: the read");

        let join = Join::host();
        ends(&join);
        rewritten(&join.shard(7).join("results.json"), other_host);
        let (found, manifest, reads) = join.judged(None);
        let other = "Quint shard 7's results record another run or attempt";
        let ended = (Code::ToolFailure, other, "tool failure");
        assert_eq!(refusal(&found), ended, "{shows}: another host's name");
        assert!(manifest.is_empty(), "{shows}: {manifest:?}");
        assert!(reads.digest(&read).is_some(), "{shows}: the read");
    }
}

/// What a row of the mixed joins changes in a join: it returns the directory of the shard
/// whose results the row then states at another revision.
type Mixed = fn(&Join) -> PathBuf;

/// A join that ends as incomplete or as a mismatch is held to the judged revision by each
/// `results.json` under its `shards`, so no such ending names a commit that a shard was not
/// made at. Each row first ends as its refusal, with every result at the judged revision, and
/// then, with the results of one shard at another revision, as the tool failure of mixed
/// commits: a join that lacks a shard's directory, by the results of the shard it holds; a
/// shard under another attempt's name; a third directory with results; and a join of the two names whose first shard ends the judgment, interrupted or by a
/// case it refused, by the results of the second shard, which the judgment did not reach. The
/// comparison's read stands among the join's reads.
#[test]
fn a_join_is_held_to_the_judged_revision_by_each_result_under_its_shards() {
    let interrupted = "the run was interrupted (exit 124)";
    let refused = "the runner exited 1: it refused made-b by its outcome: its outcome";
    let rows: [(&str, Mixed, (Code, &str, &str)); 5] = [
        (
            "a join that lacks shard 1's directory",
            |join| {
                fs::remove_dir_all(join.shard(1)).expect("the shard is removed");
                join.shard(0)
            },
            (Code::Incomplete, PRECISELY, "exhausted"),
        ),
        (
            "a shard under another attempt's name",
            |join| {
                let other = join.evidence().join("shards/quint-shard-1-42-2");
                fs::rename(join.shard(1), &other).expect("the shard is renamed");
                other
            },
            (Code::Incomplete, PRECISELY, "exhausted"),
        ),
        (
            "a third directory with results",
            |join| {
                let extra = join.evidence().join("shards/extra");
                copied(&join.shard(1), &extra);
                extra
            },
            (Code::Incomplete, PRECISELY, "exhausted"),
        ),
        (
            "the first shard interrupted, by the second shard's results",
            |join| {
                fs::write(join.shard(0).join("quint.exit"), "124\n").expect("the exit is written");
                join.shard(1)
            },
            (Code::Incomplete, interrupted, "timeout"),
        ),
        (
            "the first shard refused a case, by the second shard's results",
            |join| {
                fs::write(join.shard(0).join("quint.exit"), "1\n").expect("the exit is written");
                rewritten(&join.shard(0).join("results.json"), |results| {
                    let failure = r#"{"case": "made-b", "reason": "its outcome"}"#;
                    let failure = json::parse_unique(failure).expect("a failure");
                    results.insert("failure", failure);
                });
                join.shard(1)
            },
            (Code::Mismatch, refused, "completed"),
        ),
    ];
    let judged = "f".repeat(40);
    let mixed = format!("runner revision '{EARLIER}' differs from receipt revision '{judged}'");
    for (shows, change, stands) in rows {
        let join = Join::new();
        let shard = change(&join);
        let (control, _, _) = join.judged(None);
        assert_eq!(refusal(&control), stands, "{shows}");
        rewritten(&shard.join("results.json"), |results| {
            results.insert("revision", Value::String(EARLIER.into()));
        });
        let (found, _, reads) = join.judged(None);
        let ended = (Code::ToolFailure, mixed.as_str(), "tool failure");
        assert_eq!(refusal(&found), ended, "{shows}");
        let name = shard.file_name().expect("the shard's name");
        let results = Path::new("shards").join(name).join("results.json");
        assert!(reads.digest(&results).is_some(), "{shows}: the read");
    }
    let join = Join::new();
    fs::remove_dir_all(join.shard(1)).expect("the shard is removed");
    fs::write(join.shard(0).join("results.json"), "no JSON").expect("the results are written");
    let (found, _, _) = join.judged(None);
    let (code, reason, _) = refusal(&found);
    assert_eq!(
        code,
        Code::ToolFailure,
        "results that are no JSON: {reason}"
    );
    assert!(reason.contains("results.json"), "{reason}");
}

/// A join's `shards` that is a link, and an entry of it that is one, end the join as a tool
/// failure with nothing listed or read behind the link: the judge refuses a symbolic link, as
/// the guide to a join's replay says of it. Each row's link leads to a shard's files with
/// results at another revision than the judged one, so a judgment that follows the link ends
/// as the tool failure of mixed commits, in other words, and one that passes over it ends as
/// the row would without the link: incomplete for a `shards` that is a link and for a third
/// entry, and for a join whose first shard was interrupted and whose second is a link as
/// that interrupted run. No read of a file behind the link stands among the join's reads.
///
/// The walk that holds a join's other results to the judged revision lists sixteen entries at
/// the most: a join of its two shards and fourteen directories more ends as incomplete, by the
/// names, and with a fifteenth as a tool failure, so the walk's reads have a bound.
#[test]
fn a_link_at_a_join_s_shards_or_at_an_entry_is_a_tool_failure_with_nothing_read_behind_it() {
    let kept = |join: &Join| join.built.scratch.0.join("kept");
    let earlier = |results: &Path| {
        rewritten(results, |results| {
            results.insert("revision", Value::String(EARLIER.into()));
        });
    };
    type Linked<'a> = &'a dyn Fn(&Join) -> Vec<String>;
    let rows: [(&str, Linked<'_>, &str); 3] = [
        (
            "a shards that is a link",
            &|join| {
                earlier(&join.shard(1).join("results.json"));
                linked(&join.evidence().join("shards"), &kept(join));
                SHARDS.map(|shard| format!("shards/{shard}")).to_vec()
            },
            "Quint's shards directory is a symbolic link",
        ),
        (
            "a third entry that is a link to a shard's files",
            &|join| {
                copied(&join.shard(1), &kept(join));
                earlier(&kept(join).join("results.json"));
                symlink(kept(join), join.evidence().join("shards/extra")).expect("the link");
                vec!["shards/extra".to_owned()]
            },
            "Quint's shards directory holds 'extra', a symbolic link",
        ),
        (
            "the first shard interrupted, and the second a link to its files",
            &|join| {
                fs::write(join.shard(0).join("quint.exit"), "124\n").expect("the exit is written");
                earlier(&join.shard(1).join("results.json"));
                linked(&join.shard(1), &kept(join));
                vec![format!("shards/{}", SHARDS[1])]
            },
            "Quint's shards directory holds 'quint-shard-1-42-3', a symbolic link",
        ),
    ];
    for (shows, link, sentence) in rows {
        let join = Join::new();
        let behind = link(&join);
        let (found, manifest, reads) = join.judged(None);
        let ended = (Code::ToolFailure, sentence, "tool failure");
        assert_eq!(refusal(&found), ended, "{shows}");
        assert!(manifest.is_empty(), "{shows}: {manifest:?}");
        for directory in &behind {
            for input in INPUTS {
                let read = Path::new(directory).join(input);
                assert!(reads.digest(&read).is_none(), "{shows}: {read:?} was read");
            }
        }
    }
    for (entries, stands) in [
        (14, (Code::Incomplete, PRECISELY, "exhausted")),
        (
            15,
            (
                Code::ToolFailure,
                "Quint's shards directory holds more than 16 entries",
                "tool failure",
            ),
        ),
    ] {
        let join = Join::new();
        for entry in 0..entries {
            let extra = join.evidence().join(format!("shards/extra-{entry}"));
            fs::create_dir(extra).expect("a further entry");
        }
        let (found, _, _) = join.judged(None);
        assert_eq!(
            refusal(&found),
            stands,
            "{entries} entries beside the shards"
        );
    }
}

/// A join that its first shard ends, by a case it refused or as an interrupted run, is held to
/// its own run and attempt by the results of that shard and of the second shard, which the
/// judgment did not reach: results that state another attempt than the join's end it as the
/// tool failure the judgment gives a shard it reads to its end, in the place of the mismatch
/// or of the incomplete ending, each of which earns a receipt. Each row first ends as its
/// refusal, with every result at the join's attempt, 3 of run 42, and then, with the results
/// of one shard at attempt 2, or at run 41 and the join's attempt, as that tool failure, which
/// names the shard. A judgment that
/// holds a failed shard's results to the revision alone, and one that reads the second
/// shard's results for the revision alone, keep the row's first ending.
#[test]
fn a_join_that_its_first_shard_ends_is_held_to_its_attempt_by_both_shards_results() {
    let interrupted = "the run was interrupted (exit 124)";
    let refused = "the runner exited 1: it refused made-b by its outcome: its outcome";
    let fails = |join: &Join| {
        fs::write(join.shard(0).join("quint.exit"), "1\n").expect("the exit is written");
        rewritten(&join.shard(0).join("results.json"), |results| {
            let failure = r#"{"case": "made-b", "reason": "its outcome"}"#;
            let failure = json::parse_unique(failure).expect("a failure");
            results.insert("failure", failure);
        });
    };
    let stops = |join: &Join| {
        fs::write(join.shard(0).join("quint.exit"), "124\n").expect("the exit is written");
    };
    type Ends<'a> = &'a dyn Fn(&Join);
    type Row<'a> = (&'a str, Ends<'a>, usize, (Code, &'a str, &'a str));
    let rows: [Row<'_>; 4] = [
        (
            "the first shard refused a case, by its own results",
            &fails,
            0,
            (Code::Mismatch, refused, "completed"),
        ),
        (
            "the first shard refused a case, by the second shard's results",
            &fails,
            1,
            (Code::Mismatch, refused, "completed"),
        ),
        (
            "the first shard interrupted, by its own results",
            &stops,
            0,
            (Code::Incomplete, interrupted, "timeout"),
        ),
        (
            "the first shard interrupted, by the second shard's results",
            &stops,
            1,
            (Code::Incomplete, interrupted, "timeout"),
        ),
    ];
    for (shows, ends, shard, stands) in rows {
        for (variable, stated, other) in [
            ("GITHUB_RUN_ATTEMPT", "3", "2"),
            ("GITHUB_RUN_ID", "42", "41"),
        ] {
            let join = Join::new();
            ends(&join);
            let (control, _, _) = join.judged(None);
            assert_eq!(refusal(&control), stands, "{shows}");
            rewritten(&join.shard(shard).join("results.json"), |results| {
                let Some(Value::Object(ci)) = results.get_mut("ci") else {
                    panic!("{shows}: the results name their run");
                };
                let held = ci.get(variable);
                assert_eq!(held, Some(&Value::String(stated.into())), "{shows}");
                ci.insert(variable, Value::String(other.into()));
            });
            let (found, manifest, _) = join.judged(None);
            let other = format!("Quint shard {shard}'s results record another run or attempt");
            let ended = (Code::ToolFailure, other.as_str(), "tool failure");
            assert_eq!(refusal(&found), ended, "{shows}: {variable}");
            assert!(manifest.is_empty(), "{shows}: {manifest:?}");
        }
    }
}

#[test]
fn a_shard_off_its_layout_is_a_tool_failure_that_keeps_the_entries_before_it() {
    let misplaced = "Quint shard 1 is not an artifact directory";
    let join = Join::new();
    linked(&join.shard(1), &join.built.scratch.0.join("kept"));
    let (found, manifest, _) = join.judged(None);
    assert_eq!(
        refusal(&found),
        (Code::ToolFailure, misplaced, "tool failure")
    );
    assert_eq!(keys(&manifest), [SHARDS[0]]);
    let join = Join::new();
    fs::remove_dir_all(join.shard(1)).expect("the shard is removed");
    fs::write(join.shard(1), "").expect("a file stands at the shard");
    let (found, manifest, _) = join.judged(None);
    assert_eq!(
        refusal(&found),
        (Code::ToolFailure, misplaced, "tool failure")
    );
    assert_eq!(keys(&manifest), [SHARDS[0]]);
    for input in INPUTS {
        let join = Join::new();
        linked(
            &join.shard(1).join(input),
            &join.built.scratch.0.join("kept"),
        );
        let (found, manifest, _) = join.judged(None);
        assert_eq!(
            refusal(&found),
            (
                Code::ToolFailure,
                "Quint shard 1 contains a symbolic link",
                "tool failure"
            ),
            "{input}"
        );
        assert_eq!(keys(&manifest), [SHARDS[0]], "{input}");
    }
    let join = Join::new();
    linked(
        &join.shard(0).join("quint.txt"),
        &join.built.scratch.0.join("kept"),
    );
    let (found, manifest, reads) = join.judged(None);
    assert_eq!(refusal(&found).1, "Quint shard 0 contains a symbolic link");
    assert!(manifest.is_empty());
    assert_eq!(reads, Reads::new(), "a refusal at shard 0 reads nothing");
}

#[test]
fn a_shard_without_its_identity_or_its_log_gets_no_entry() {
    let join = Join::new();
    fs::remove_file(join.shard(1).join("identity.json")).expect("the record is removed");
    let (found, manifest, _) = join.judged(None);
    let (code, reason, _) = refusal(&found);
    assert_eq!(code, Code::ToolFailure);
    assert!(
        reason.starts_with("unreadable ") && reason.contains("identity.json"),
        "{reason}"
    );
    assert_eq!(keys(&manifest), [SHARDS[0]]);
    let join = Join::new();
    fs::write(join.shard(1).join("identity.json"), "[]").expect("the record is a list");
    let (found, _, _) = join.judged(None);
    assert!(
        refusal(&found)
            .1
            .ends_with("the JSON root is not an object")
    );
    let join = Join::new();
    fs::remove_file(join.shard(1).join("quint.txt")).expect("the log is removed");
    let (found, manifest, reads) = join.judged(None);
    assert!(matches!(found, Err(Error::Os(_))), "{found:?}");
    assert_eq!(keys(&manifest), [SHARDS[0]]);
    let results = Path::new("shards").join(SHARDS[1]).join("results.json");
    assert!(
        reads.digest(&results).is_some(),
        "the shard's judged files stay recorded"
    );
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir(to).expect("the directory is made");
    for entry in fs::read_dir(from).expect("the directory lists") {
        let entry = entry.expect("the directory lists");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copied(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("the file is copied");
        }
    }
}

fn rewritten(path: &Path, change: impl FnOnce(&mut Object)) {
    let text = fs::read_to_string(path).expect("the file reads");
    let Ok(Value::Object(mut object)) = json::parse_unique(&text) else {
        panic!("{} is no JSON object", path.display());
    };
    change(&mut object);
    fs::write(path, json::line(&Value::Object(object))).expect("the file is written");
}

#[test]
fn a_case_judged_in_both_shards_is_a_tool_failure() {
    let join = Join::new();
    fs::remove_dir_all(join.shard(1)).expect("shard 1 is removed");
    copied(&join.shard(0), &join.shard(1));
    rewritten(&join.shard(1).join("identity.json"), |record| {
        let Some(Value::Object(marker)) = record.get_mut("shard") else {
            panic!("the record holds no shard");
        };
        marker.insert("index", Value::Integer(1u64.into()));
    });
    let (found, manifest, _) = join.judged(Some(&|cases, _| shard_cases(cases, &join.run, 0)));
    assert_eq!(
        refusal(&found),
        (
            Code::ToolFailure,
            "Quint shard results overlap",
            "tool failure"
        )
    );
    assert_eq!(keys(&manifest), [SHARDS[0]]);
}

#[test]
fn judged_cases_short_of_the_declared_ones_are_incomplete() {
    let join = Join::new();
    let argv = join.shard(1).join("quint.argv");
    let lines: Vec<String> = fs::read_to_string(&argv)
        .expect("the command reads")
        .lines()
        .take(9)
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(&argv, lines.concat()).expect("the command is written");
    rewritten(&join.shard(1).join("results.json"), |results| {
        results.insert("results", Value::Array(Vec::new()));
    });
    let (found, manifest, _) = join.judged(Some(&|cases, index| match index {
        0 => shard_cases(cases, &join.run, 0),
        _ => Ok(Vec::new()),
    }));
    assert_eq!(
        refusal(&found),
        (
            Code::Incomplete,
            "Quint shard cases do not cover the declaration",
            "exhausted"
        )
    );
    assert_eq!(keys(&manifest), SHARDS);
}

#[test]
fn the_manifest_is_written_sorted_at_an_indent_of_two_with_a_line_feed() {
    let mut inputs = Object::new();
    inputs.insert("quint.txt", Value::String("b".into()));
    inputs.insert("identity.json", Value::String("a".into()));
    let mut entry = Object::new();
    entry.insert("inputs", Value::Object(inputs));
    entry.insert("case_logs_sha256", Value::String("c".into()));
    entry.insert("cases", Value::Integer(2u64.into()));
    let mut manifest = Object::new();
    manifest.insert("quint-shard-0-42-3", Value::Object(entry));
    let lines = [
        "{",
        "  \"quint-shard-0-42-3\": {",
        "    \"case_logs_sha256\": \"c\",",
        "    \"cases\": 2,",
        "    \"inputs\": {",
        "      \"identity.json\": \"a\",",
        "      \"quint.txt\": \"b\"",
        "    }",
        "  }",
        "}",
        "",
    ];
    assert_eq!(shard_manifest(&manifest), lines.join("\n"));
    assert_eq!(shard_manifest(&Object::new()), "{}\n");
}

#[test]
fn each_manifest_entry_takes_one_provenance_line_of_the_four_tools() {
    let registry = match json::parse_unique(
        "{\"java\": {\"version\": \"21\", \"install\": \"j\"}, \
          \"node\": {\"version\": \"v24\", \"install\": \"n\"}, \
          \"apalache\": {\"version\": 0.62, \"install\": null}, \
          \"quint\": {\"version\": [8], \"install\": \"q\"}}",
    ) {
        Ok(Value::Object(registry)) => registry,
        other => panic!("{other:?}"),
    };
    let run = run_of(GITHUB);
    let mut manifest = Object::new();
    assert_eq!(
        shard_pins(&registry, &manifest, &run).expect("no line"),
        Vec::<String>::new()
    );
    let tools = "java 21 tree sha256 j; node v24 tree sha256 n; apalache 0.62 tree sha256 None; \
                 quint [8] tree sha256 q";
    manifest.insert("first", Value::Null);
    assert_eq!(
        shard_pins(&registry, &manifest, &run).expect("one line"),
        [format!("- Quint shard 0: {tools}")]
    );
    manifest.insert("second", Value::Null);
    assert_eq!(
        shard_pins(&registry, &manifest, &run).expect("two lines"),
        [
            format!("- Quint shard 0: {tools}"),
            format!("- Quint shard 1: {tools}")
        ]
    );
    let mut short = registry.clone();
    short.remove("node");
    assert!(matches!(shard_pins(&short, &manifest, &run), Err(Error::Key(key)) if key == "'node'"));
    assert!(
        shard_pins(&short, &Object::new(), &run)
            .expect("no entry reads no tool")
            .is_empty()
    );
    // A host run's manifest of eight entries takes eight lines, one for each index.
    for name in HOST_SHARDS {
        manifest.insert(name, Value::Null);
    }
    manifest.remove("first").expect("the entry stands");
    manifest.remove("second").expect("the entry stands");
    let lines: Vec<String> = [0, 1, 2, 3, 4, 5, 6, 7]
        .iter()
        .map(|index| format!("- Quint shard {index}: {tools}"))
        .collect();
    assert_eq!(
        shard_pins(&registry, &manifest, &run_of(HOSTED)).expect("eight lines"),
        lines
    );
    // A GitHub run's join pairs its two shards with the first two of them.
    assert_eq!(
        shard_pins(&registry, &manifest, &run).expect("two lines"),
        lines[..2]
    );
}
