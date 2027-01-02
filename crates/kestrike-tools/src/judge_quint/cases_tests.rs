//! The cases hold [`run_checks`] and [`judge_cases`] to the made evidence of a single run and of one
//! shard of a join, each changed one lane file, one member or one entry at a time.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::cases::{Outcomes, Reads, RunPaths, judge_cases, pin_of, run_checks};
use super::derive_tests::{
    Built, GITHUB, HOST, HOSTED, LOG, Made, PRODUCER, Variables, cases, held, joined, parsed,
    run_of, set, shard_of, single,
};
use super::models::with_judge;
use super::registry::Pinned;
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::quint_check::{Case, CaseFields, Command, Expected};
use crate::text::Text;

const REGISTRY: &str = "top/verification/quint/expected.json";
const ARGV: &str = "refused: the lane's runner command differs from its declared Quint argv";
const EARLIER: &str = "1111111111111111111111111111111111111111";

/// The arguments of one call over passing evidence. `index` is the judged shard, `run` the join's
/// variables, `below` the evidence directory and `names` the case set.
struct Set {
    built: Built,
    below: String,
    index: usize,
    run: Option<Variables>,
    names: Vec<&'static str>,
    registry: Object,
    record: Object,
    listing: fn(Object) -> Result<Object, Error>,
    directory: PathBuf,
    revision: Option<Text>,
    pinned: Pinned,
}

fn of(built: Built, below: String, run: Option<(usize, Variables)>) -> Set {
    let read =
        |path: &str| parsed(std::str::from_utf8(&built.written[path]).expect("the file is UTF-8"));
    let index = run.map(|(index, _)| index);
    Set {
        registry: read(REGISTRY),
        record: read(&format!("{below}/identity.json")),
        directory: built.scratch.0.clone(),
        built,
        below,
        index: index.unwrap_or_default(),
        run: run.map(|(_, variables)| variables),
        names: held(index).to_vec(),
        listing: Ok,
        revision: Some(Text::from("f".repeat(40))),
        pinned: Pinned::Checked,
    }
}

fn alone() -> Set {
    of(single(), "evidence".to_owned(), None)
}

/// The directory named for shard 1 of a join of the run `variables`, judged with the case set
/// that this fixture gives it, `made-a` and `made-t`: `judge_cases` takes its cases from its
/// caller. Under a GitHub run the set is the listing of shard 1. Under a host run it is no
/// shard's listing, since the two names stand in the shards 5 and 7 of eight: a host row shows
/// what `judge_cases` does with a given set, and no shard that a host join takes.
fn shard_with_given_cases(variables: Variables) -> Set {
    let below = format!("evidence/shards/{}", shard_of(1, variables));
    of(joined(variables), below, Some((1, variables)))
}

impl Set {
    fn at(&self, name: &str) -> PathBuf {
        self.built.scratch.0.join(&self.below).join(name)
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.at(name), text).expect("the file is written");
    }

    fn remove(&self, name: &str) {
        let path = self.at(name);
        if path.is_dir() {
            fs::remove_dir_all(path).expect("the directory leaves");
        } else {
            fs::remove_file(path).expect("the file leaves");
        }
    }

    /// Puts a link in the place of the entry `name`, which moves to its target.
    fn link(&self, name: &str) {
        let kept = self.built.scratch.0.join("kept");
        fs::rename(self.at(name), &kept).expect("the entry moves");
        symlink(kept, self.at(name)).expect("the link is made");
    }

    /// Replaces the one `from` of the lane file `name` by `to`.
    fn replace(&self, name: &str, from: &str, to: &str) {
        let text = fs::read_to_string(self.at(name)).expect("the file reads");
        assert_eq!(text.matches(from).count(), 1, "{from:?} in {name}");
        self.write(name, text.replace(from, to));
    }

    fn results(&mut self, path: &[&str], value: &str) {
        let name = format!("{}/results.json", self.below);
        self.built.set(&name, path, value);
    }

    /// Calls `judge`, with what each function of this module takes, and returns its result with the
    /// names of the lane files it recorded a digest for.
    fn called<T>(&self, whole: impl FnOnce(&Set, &Object, &mut Reads) -> T) -> (T, String) {
        let mut record = self.record.clone();
        if let Some(Value::Object(models)) = record.get("models") {
            let models = with_judge(models);
            record.insert("models", Value::Object(models));
        }
        let mut reads = Reads::new();
        let found = whole(self, &record, &mut reads);
        let mut read = Vec::new();
        for name in ["quint.argv", "quint.exit", "results.json"] {
            if let Some(digest) = reads.digest(Path::new(name)) {
                let bytes = fs::read(self.at(name)).expect("a recorded file reads");
                assert_eq!(digest, hexdigest(&bytes), "{name}");
                read.push(name.split('.').nth(usize::from(name.starts_with("quint"))));
            }
        }
        let read: Vec<&str> = read.into_iter().flatten().collect();
        (found, read.join(" "))
    }

    fn checks(&self) -> (Result<RunPaths, Error>, String) {
        self.called(|set, record, reads| {
            let run = set.run.map(run_of);
            let listing = (set.listing)(set.built.listing());
            let digest = hexdigest(&set.built.written[REGISTRY]);
            run_checks(
                (&set.registry, &digest),
                &set.at(""),
                record,
                &set.names,
                run.as_ref().map(|run| (set.index, run)),
                match &listing {
                    Ok(listing) => Ok(listing),
                    Err(_) => (set.listing)(Object::new()).map(|_| unreachable!("it fails")),
                },
                &set.directory,
                reads,
            )
        })
    }

    fn judged(&self) -> (Result<Outcomes, Error>, String) {
        self.called(|set, record, reads| {
            let run = set.run.map(run_of);
            let (listing, own) = (set.built.listing(), cases());
            let named = |name: &&str| own.iter().find(|case| case.fields().name == **name);
            let own: Vec<&Case> = set.names.iter().map(|name| named(name).unwrap()).collect();
            let digest = hexdigest(&set.built.written[REGISTRY]);
            judge_cases(
                &Made::default(),
                (&set.registry, &digest),
                &set.at(""),
                record,
                set.revision.as_ref(),
                &own,
                set.pinned,
                run.as_ref().map(|run| (set.index, run)),
                Ok(&listing),
                &set.directory,
                reads,
            )
        })
    }

    /// The error that both functions end in behind the same lane files, with the names of the files
    /// they read.
    fn refused(&self) -> (String, String) {
        let (checked, read) = self.checks();
        let checked = self.worded(checked.expect_err("the checks refuse"));
        let (judged, _) = self.judged();
        let judged = self.worded(judged.expect_err("the judgment refuses"));
        assert_eq!(checked, judged);
        (checked, read)
    }

    /// The error's class and its text, with `{dir}` for the evidence directory and `{top}` for the
    /// scratch directory.
    fn worded(&self, error: Error) -> String {
        let class = match &error {
            Error::Refusal(refusal) => match (refusal.code(), refusal.completion()) {
                (Code::ToolFailure, "tool failure") => "refused",
                (Code::Mismatch, "completed") => "mismatch",
                (Code::Incomplete, "timeout") => "interrupted",
                other => panic!("{other:?}: {error}"),
            },
            Error::Key(_) => "key",
            Error::Type(_) => "type",
            Error::Value(_) => "value",
            Error::Os(_) => "os",
            other => panic!("another class: {other:?}"),
        };
        let text = |path: &Path| path.to_str().expect("a UTF-8 path").to_owned();
        let directory = self.built.scratch.0.join(&self.below);
        let named = format!("{class}: {error}").replace(&text(&directory), "{dir}");
        named.replace(&text(&self.built.scratch.0), "{top}")
    }
}

/// The refusal behind a change of passing evidence, whatever files it read.
fn refusal(mut set: Set, change: impl FnOnce(&mut Set)) -> String {
    change(&mut set);
    set.refused().0
}

/// The refusal of the results record behind a change of passing evidence.
fn unjudged(mut set: Set, change: impl FnOnce(&mut Set)) -> String {
    change(&mut set);
    let (found, read) = set.judged();
    assert_eq!(read, "argv exit results");
    set.worded(found.expect_err("the judgment refuses"))
}

/// A single run's output is its own resolved `quint` directory and its Quint path the record's,
/// resolved; a shard's are the paths its producer recorded.
#[test]
fn passing_lane_files_give_the_directory_the_output_and_the_quint_path() {
    let paths = |set: &Set| {
        let (paths, read) = set.checks();
        assert_eq!(read, "argv exit");
        let paths = paths.unwrap_or_else(|error| panic!("{}", set.worded(error)));
        let text = |text: &Text| PathBuf::from(text.to_os().expect("a path"));
        (
            paths.directory().to_path_buf(),
            text(paths.output()),
            text(paths.quint()),
        )
    };
    let set = alone();
    let scratch = fs::canonicalize(&set.built.scratch.0).expect("the directory resolves");
    let quint = scratch.join("evidence/quint");
    let wanted = (quint.clone(), quint.clone(), scratch.join("tools/quint"));
    assert_eq!(paths(&set), wanted);
    for exit in ["", " +0_0 \n", "\u{660}\n", "\u{c}-0\u{1c}"] {
        if !exit.is_empty() {
            set.write("quint.exit", exit);
        }
        assert_eq!(paths(&set), wanted, "{exit:?}");
    }
    let argv = fs::read_to_string(set.at("quint.argv")).expect("the command reads");
    for argv in [
        argv.replace('\n', "\r\n"),
        argv.trim_end().to_owned(),
        argv.replacen('\n', "\u{c}", 1)
            .replacen('\n', "\u{2028}", 1),
        argv.replace("/usr/bin/bash", "bash"),
        argv.replace("/usr/bin/bash", "/bin/bash/"),
        argv.replace("/evidence/quint", "/evidence/./quint/"),
        argv.replace(
            &format!("{}/evidence/quint", set.built.scratch.0.display()),
            "evidence/quint",
        ),
    ] {
        set.write("quint.argv", &argv);
        assert_eq!(paths(&set), wanted, "{argv:?}");
    }

    let mut relative = alone();
    let own = format!("{}/tools/quint", relative.built.scratch.0.display());
    relative.replace("quint.argv", &own, "./tools/../tools/quint");
    set_path(&mut relative.record, "./tools/../tools/quint");
    assert_eq!(paths(&relative).2.file_name(), Some("quint".as_ref()));
    relative.directory = relative.built.scratch.0.join("other");
    fs::create_dir_all(relative.directory.join("tools")).expect("the directory is made");
    assert!(paths(&relative).2.ends_with("other/tools/quint"));

    let linked = alone();
    linked.link("quint");
    let kept = fs::canonicalize(linked.built.scratch.0.join("kept")).expect("it resolves");
    assert_eq!(paths(&linked).0, kept);
    linked.remove("quint");
    linked.write("quint", "a file\n");
    assert!(paths(&linked).0.ends_with("evidence/quint"));

    for variables in [GITHUB, HOSTED] {
        let set = shard_with_given_cases(variables);
        let (directory, output, quint) = paths(&set);
        assert!(directory.ends_with(format!("{}/quint", shard_of(1, variables))));
        assert_eq!((output, quint), ("/work/1/quint".into(), PRODUCER.into()));
    }
}

fn set_path(record: &mut Object, path: &str) {
    set(
        record,
        &["quint", "path"],
        &json::line(&Value::String(path.into())),
    );
}

#[test]
fn an_identity_off_the_registry_or_the_listing_ends_ahead_of_the_lane_files() {
    let without = |change: fn(&mut Set)| {
        let mut set = alone();
        set.remove("quint.argv");
        change(&mut set);
        let (found, read) = set.checks();
        assert_eq!(read, "");
        set.worded(found.expect_err("the identity is refused"))
    };
    let node = without(|set| self::set(&mut set.record, &["node", "version"], "7"));
    assert_eq!(node, "refused: node reports 7, declared v24");
    let models = without(|set| self::set(&mut set.record, &["models"], "{}"));
    assert!(
        models.starts_with("refused: the model, runner or replay source"),
        "{models}"
    );
    let listing = without(|set| {
        set.listing = |_| Err(Error::Os(io::Error::from_raw_os_error(libc::ENOENT)));
    });
    assert!(listing.starts_with("os: "), "{listing}");
}

/// The command is read ahead of the exit, and both ahead of a shard's `quint` entry. A file that
/// decodes is recorded, an exit that is no integer included.
#[test]
fn an_unreadable_command_or_exit_is_a_tool_failure() {
    let lead = "refused: the lane recorded no runner command or exit: ";
    let absent = format!("{lead}No such file or directory (os error 2)");
    for (gone, read) in [
        (&["quint.argv", "quint.exit"][..], ""),
        (&["quint.exit"], "argv"),
    ] {
        let set = shard_with_given_cases(GITHUB);
        gone.iter().for_each(|name| set.remove(name));
        set.remove("quint");
        assert_eq!(set.refused(), (absent.clone(), read.to_owned()));
    }
    let literal = "invalid literal for int() with base 10: ";
    for (exit, shown) in [
        ("x\n", "'x'"),
        ("", "''"),
        ("\u{663}x", "'\u{663}x'"),
        ("0.0", "'0.0'"),
        ("0x0", "'0x0'"),
        ("1__0", "'1__0'"),
        ("0 0", "'0 0'"),
    ] {
        let set = alone();
        set.write("quint.exit", exit);
        let ended = (format!("{lead}{literal}{shown}"), "argv exit".to_owned());
        assert_eq!(set.refused(), ended);
    }
    let set = alone();
    set.write("quint.exit", "1".repeat(4301));
    assert!(set.refused().0.starts_with(lead));
    for (name, read) in [("quint.argv", ""), ("quint.exit", "argv")] {
        let set = alone();
        set.write(name, b"\xff\n");
        let (refusal, found) = set.refused();
        assert!(
            refusal.starts_with(&format!("{lead}invalid utf-8")),
            "{refusal}"
        );
        assert_eq!(found, read);
        let set = alone();
        set.link(name);
        let linked = format!("{lead}{name} is a symbolic link");
        assert_eq!(set.refused(), (linked, read.to_owned()));
        set.remove(name);
        fs::create_dir(set.at(name)).expect("the directory is made");
        assert_eq!(set.refused().0, format!("{lead}{name} is no regular file"));
    }
}

/// A shard's `quint` entry is a directory of its own; a single run's resolves with its links.
#[test]
fn a_shard_without_a_raw_case_directory_is_refused_ahead_of_its_record() {
    let raw = "refused: Quint shard 1 has no raw case directory";
    let changes: [fn(&mut Set); 4] = [
        |set| set.link("quint"),
        |set| set.remove("quint"),
        |set| {
            set.remove("quint");
            set.write("quint", "a file\n");
        },
        |set| {
            set.remove("quint");
            symlink("absent", set.at("quint")).expect("the link is made");
        },
    ];
    for change in changes {
        let refused = refusal(shard_with_given_cases(GITHUB), |set| {
            change(set);
            self::set(&mut set.record, &["shard"], "");
        });
        assert_eq!(refused, raw);
    }
    let looped = refusal(alone(), |set| {
        set.remove("quint");
        symlink("quint", set.at("quint")).expect("the link is made");
    });
    let lead = "refused: {dir}/quint cannot be resolved: ";
    assert!(looped.starts_with(lead), "{looped}");
}

/// A path of the record or of a command's ninth line is spelled in its refusal as it was given.
#[test]
fn a_single_run_s_paths_that_cannot_be_resolved_end_the_checks() {
    for (path, wanted) in [
        ("", "key: 'path'"),
        ("7", "type: "),
        (r#""a\u0000b""#, "value: embedded null byte"),
        (r#""a\ud800b""#, "value: 'a\\ud800b' holds a surrogate"),
        (
            r#""loop/quint""#,
            "refused: loop/quint cannot be resolved: ",
        ),
    ] {
        let refused = refusal(alone(), |set| {
            symlink("loop", set.directory.join("loop")).expect("the link is made");
            self::set(&mut set.record, &["quint", "path"], path);
        });
        assert!(refused.starts_with(wanted), "{path}: {refused}");
    }
    for (line, wanted) in [
        ("loop/quint", "refused: loop/quint cannot be resolved: "),
        ("a\0b", "value: embedded null byte"),
    ] {
        let refused = refusal(alone(), |set| {
            symlink("loop", set.directory.join("loop")).expect("the link is made");
            let own = format!("{}/evidence/quint", set.built.scratch.0.display());
            set.replace("quint.argv", &own, line);
        });
        assert!(refused.starts_with(wanted), "{line}: {refused}");
    }
}

/// The record's shard is held to the join in this order: its index and run, a host run's registry,
/// the output, the executable and the launcher as producer paths, and the tree they lie in.
#[test]
fn a_shard_s_record_of_another_shard_run_registry_or_tree_is_refused() {
    let edited = |variables, edits: &[(&[&str], &str)]| {
        refusal(shard_with_given_cases(variables), |set| {
            for (path, value) in edits {
                self::set(&mut set.record, path, value);
            }
        })
    };
    let another = "refused: Quint shard 1 records another shard, run or attempt";
    let zeros: (&[&str], &str) = (&["shard", "registry"], "0");
    for variables in [GITHUB, HOSTED] {
        let host = r#"{"QUINT_HOST_RUN": "host-20261204T112307Z-00000000"}"#;
        let ci = r#"{"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "4"}"#;
        let numbers = r#"{"GITHUB_RUN_ID": 42, "GITHUB_RUN_ATTEMPT": 3}"#;
        for (path, value) in [
            (&["shard"][..], ""),
            (&["shard"], "[]"),
            (&["shard", "index"], ""),
            (&["shard", "index"], "0"),
            (&["shard", "index"], "true"),
            (&["shard", "index"], "1.0"),
            (&["shard", "index"], r#""1""#),
            (&["shard", "host"], host),
            (&["shard", "ci"], ci),
            (&["shard", "ci"], numbers),
            (&["shard", "ci"], "{}"),
        ] {
            assert_eq!(
                edited(variables, &[(path, value)]),
                another,
                "{path:?}: {value}"
            );
        }
        assert_eq!(
            edited(variables, &[zeros, (&["shard", "index"], "true")]),
            another
        );
    }
    let mut first = shard_with_given_cases(GITHUB);
    first.index = 0;
    assert_eq!(first.refused().0, another.replace("shard 1", "shard 0"));
    let registry = "refused: Quint shard 1 records another registry than this checkout's \
                    verification/quint/expected.json: ";
    let output: (&[&str], &str) = (&["shard", "output"], "");
    assert_eq!(edited(HOSTED, &[zeros, output]), format!("{registry}0"));
    let none: (&[&str], &str) = (&["shard", "registry"], "");
    assert_eq!(edited(HOSTED, &[none]), format!("{registry}None"));
    let (found, _) = {
        let mut set = shard_with_given_cases(GITHUB);
        self::set(&mut set.record, zeros.0, zeros.1);
        set.checks()
    };
    found.expect("a GitHub run's record binds no registry");

    let foreign = "refused: Quint shard 1 has a foreign output or Quint executable";
    let invalid = "refused: Quint producer path is invalid: ";
    let relative = "refused: Quint producer path is not normalized: ";
    let executable = &["shard", "executable"][..];
    let launcher = &["quint", "path"][..];
    let output = output.0;
    for (edits, wanted) in [
        (
            &[(output, ""), (executable, "7")][..],
            format!("{invalid}None"),
        ),
        (&[(output, r#""1/quint""#)], format!("{relative}'1/quint'")),
        (
            &[(executable, ""), (launcher, "")],
            format!("{invalid}None"),
        ),
        (&[(launcher, "")], "key: 'path'".to_owned()),
        (
            &[(launcher, r#""bin/quint""#), (output, r#""/work/other""#)],
            format!("{relative}'bin/quint'"),
        ),
        (&[(output, r#""/work/1/other""#)], foreign.to_owned()),
        (&[(output, r#""/""#)], foreign.to_owned()),
        (&[(executable, r#""/usr/bin/quint""#)], foreign.to_owned()),
        (
            &[(executable, r#""/opt/quint/npm/node_modules2/.bin/quint""#)],
            foreign.to_owned(),
        ),
        (&[(executable, r#""/opt/quint/npm""#)], foreign.to_owned()),
        (&[(launcher, r#""/quint""#)], foreign.to_owned()),
    ] {
        assert_eq!(edited(GITHUB, edits), wanted, "{edits:?}");
    }
    // The launcher's second parent is the root of the tree the executable may lie in.
    for (path, executable) in [
        (PRODUCER, "/opt/quint/npm/node_modules"),
        (PRODUCER, "/opt/quint/npm/node_modules/@quint/cli.js"),
        ("/bin/quint", "/elsewhere/quint"),
    ] {
        let mut set = shard_with_given_cases(GITHUB);
        set_path(&mut set.record, path);
        set.replace("quint.argv", PRODUCER, path);
        let named = json::line(&Value::String(executable.into()));
        self::set(&mut set.record, &["shard", "executable"], &named);
        let (paths, _) = set.checks();
        let paths = paths.unwrap_or_else(|error| panic!("{}", set.worded(error)));
        assert_eq!(paths.quint().to_str(), Some(executable));
    }
}

#[test]
fn a_command_other_than_the_declared_one_is_refused_ahead_of_its_exit() {
    for (from, to) in [
        ("/usr/bin/bash", "/usr/bin/python2"),
        ("/usr/bin/bash", " bash"),
        ("/usr/bin/bash", "bash/x"),
        ("/usr/bin/bash", "/bin/bash5"),
        ("scripts/tool.sh", "scripts/tools.sh"),
        ("quint-check", "quint-checks"),
        ("--quint\n", "--Quint\n"),
        ("/tools/quint", "/tools/./quint"),
        ("--workers\n8", "--workers\n1"),
        ("--output\n", "--out\n"),
        ("/evidence/quint", "/elsewhere"),
        ("/evidence/quint\n", "/evidence/quint\n--case\nmade-a\n"),
        ("/evidence/quint\n", "/evidence/quint\n\n"),
    ] {
        let refused = refusal(alone(), |set| {
            set.replace("quint.argv", from, to);
            set.write("quint.exit", "124\n");
        });
        assert_eq!(refused, ARGV, "{to:?}");
    }
    for argv in ["", "\n", "bash\n"] {
        assert_eq!(
            refusal(alone(), |set| set.write("quint.argv", argv)),
            ARGV,
            "{argv:?}"
        );
    }
    let shorter = |set: &mut Set| {
        let argv = fs::read_to_string(set.at("quint.argv")).expect("the command reads");
        let lines: Vec<&str> = argv.lines().take(8).collect();
        set.write("quint.argv", lines.join("\n"));
    };
    assert_eq!(refusal(alone(), shorter), ARGV);
    for (from, to) in [
        ("made-t", "made-b"),
        ("--case\nmade-t\n", ""),
        ("--case\nmade-t\n", "--case\nmade-t\n--case\nmade-t\n"),
        ("made-a\n--case\nmade-t", "made-t\n--case\nmade-a"),
        ("/work/1/quint", "/work/0/quint"),
    ] {
        let refused = refusal(shard_with_given_cases(HOSTED), |set| {
            set.replace("quint.argv", from, to)
        });
        assert_eq!(refused, ARGV, "{to:?}");
    }
    let absent = refusal(alone(), |set| {
        self::set(&mut set.registry, &["workers"], "");
        set.write("quint.argv", "");
    });
    assert_eq!(absent, "key: 'workers'");
    for (workers, word) in [("8.0", None), ("[8]", Some("[8]")), ("true", Some("True"))] {
        let mut set = alone();
        self::set(&mut set.registry, &["workers"], workers);
        assert_eq!(set.refused().0, ARGV);
        if let Some(word) = word {
            set.replace("quint.argv", "\n8\n", &format!("\n{word}\n"));
            assert!(set.checks().0.is_ok(), "{workers}");
        }
    }
}

/// The options name each distinct case once, in byte order, whatever the order of the case set.
#[test]
fn a_shard_s_cases_give_one_option_each_in_byte_order() {
    for names in [vec!["made-t", "made-a"], vec!["made-a", "made-t", "made-a"]] {
        let mut set = shard_with_given_cases(GITHUB);
        set.names = names;
        assert!(set.checks().0.is_ok(), "{:?}", set.names);
    }
}

/// An interrupted run is incomplete whatever its results record, and any other failed exit is a
/// mismatch where the record's failure names a case and a tool failure elsewhere.
#[test]
fn a_run_of_another_exit_than_zero_ends_by_its_exit_and_its_recorded_failure() {
    for (exit, code) in [
        ("124\n", 124),
        ("130", 130),
        ("143", 143),
        ("\u{ff11}\u{ff12}\u{ff14}", 124),
    ] {
        for gone in [false, true] {
            let mut set = alone();
            set.results(&["failure"], r#"{"case": "made-a"}"#);
            set.write("quint.exit", exit);
            if gone {
                set.remove("results.json");
            }
            let ended = format!("interrupted: the run was interrupted (exit {code})");
            assert_eq!(set.refused(), (ended, "argv exit".to_owned()));
        }
    }
    let unrecorded =
        |exit: &str| format!("refused: the runner exited {exit} before recording a case outcome");
    let refused = |case: &str, reason: &str| {
        format!("mismatch: the runner exited 1: it refused {case} by its outcome: {reason}")
    };
    for (failure, wanted) in [
        (
            r#"{"case": "made-a", "reason": "it fails"}"#,
            refused("made-a", "it fails"),
        ),
        (r#"{"case": 5}"#, refused("5", "None")),
        (
            r#"{"case": true, "reason": ["x", 1.0]}"#,
            refused("True", "['x', 1.0]"),
        ),
        ("null", unrecorded("1")),
        ("", unrecorded("1")),
        ("{}", unrecorded("1")),
        (r#"{"case": ""}"#, unrecorded("1")),
        (r#"{"case": 0}"#, unrecorded("1")),
        (r#"["case"]"#, unrecorded("1")),
        (r#""case""#, unrecorded("1")),
    ] {
        let mut set = alone();
        set.write("quint.exit", "1\n");
        set.results(&["failure"], failure);
        assert_eq!(
            set.refused(),
            (wanted, "argv exit results".to_owned()),
            "{failure}"
        );
    }
    let mut set = alone();
    set.write("quint.exit", "-9\n");
    set.results(&["failure"], r#"{"case": "made-a", "reason": "it fails"}"#);
    let named = refused("made-a", "it fails").replace("exited 1", "exited -9");
    assert_eq!(set.refused(), (named, "argv exit results".to_owned()));
    let changes: [fn(&Set); 3] = [
        |set| set.remove("results.json"),
        |set| {
            set.remove("results.json");
            fs::create_dir(set.at("results.json")).expect("the directory is made");
        },
        |set| {
            set.remove("results.json");
            symlink("absent", set.at("results.json")).expect("the link is made");
        },
    ];
    for change in changes {
        let set = alone();
        set.write("quint.exit", "-9\n");
        change(&set);
        assert_eq!(set.refused(), (unrecorded("-9"), "argv exit".to_owned()));
    }
    let set = alone();
    set.write("quint.exit", "1\n");
    set.link("results.json");
    let lead = "refused: unreadable {dir}/results.json: ";
    let linked = format!("{lead}results.json is a symbolic link");
    assert_eq!(set.refused(), (linked, "argv exit".to_owned()));
}

/// A run that was interrupted or that failed is held to the judged revision wherever its runner
/// wrote its results, ahead of its exit's refusal. A run that left no results states no revision.
/// Each of the three exits of an interrupted run, 124, 130 and 143, is held so, and an interrupted
/// run whose results name a failure ends as incomplete and as no mismatch. A runner whose write to
/// one of its streams failed exits with the code of that failure, 120 by the runner's own text, and
/// where the write was a case's progress line its results name that case as the failure: such a run
/// is a tool failure with or without results, and a judgment that reads the named case of every
/// failed exit as a case the runner refused by its outcome ends it as a mismatch. Each row also
/// holds the judgment to its reads: `results.json` is read where it stands.
#[test]
fn an_interrupted_or_a_failed_run_is_held_to_the_judged_revision_where_its_results_stand() {
    let judged = "f".repeat(40);
    let earlier = format!("\"{EARLIER}\"");
    for exit in ["124\n", "1\n"] {
        for (revision, recorded) in [
            (earlier.as_str(), format!("'{EARLIER}'")),
            ("", "None".into()),
        ] {
            let mut set = alone();
            set.write("quint.exit", exit);
            set.results(&["failure"], r#"{"case": "made-a"}"#);
            set.results(&["revision"], revision);
            let (found, read) = set.judged();
            let sentence = format!(
                "refused: runner revision {recorded} differs from receipt revision '{judged}'"
            );
            assert_eq!(set.worded(found.expect_err("mixed commits")), sentence);
            assert_eq!(read, "argv exit results");
            set.remove("results.json");
            let (found, read) = set.judged();
            let ended = set.worded(found.expect_err("the exit is refused"));
            assert!(ended.contains("exit"), "{ended}");
            assert_eq!(read, "argv exit");
        }
    }
    let refused = r#"{"case": "made-a", "reason": "its outcome"}"#;
    let unwritten =
        r#"{"case": "made-a", "reason": "made-a: standard output: Broken pipe (os error 32)"}"#;
    let stream = "refused: the runner exited 120: a write to one of its streams failed, which is no \
                  outcome of a case";
    let mixed =
        format!("refused: runner revision '{EARLIER}' differs from receipt revision '{judged}'");
    let interrupted = |exit: &str| format!("interrupted: the run was interrupted (exit {exit})");
    // What the row shows, the runner's exit, the results where they stand (whether they state
    // the judged revision, and their failure), and the refusal the judgment ends in.
    type Stopped<'a> = (&'a str, &'a str, Option<(bool, &'a str)>, String);
    let rows: [Stopped<'_>; 8] = [
        (
            "an interrupted run whose results name a failure, at the judged revision",
            "124",
            Some((true, refused)),
            interrupted("124"),
        ),
        (
            "an interrupted run whose results name a failure, at another revision",
            "124",
            Some((false, refused)),
            mixed.clone(),
        ),
        (
            "a run that an interrupt stopped, with results of the judged revision",
            "130",
            Some((true, "null")),
            interrupted("130"),
        ),
        (
            "a run that an interrupt stopped, with results of another revision",
            "130",
            Some((false, "null")),
            mixed.clone(),
        ),
        (
            "a run that a termination stopped, with results of the judged revision",
            "143",
            Some((true, "null")),
            interrupted("143"),
        ),
        (
            "a run that a termination stopped, with results of another revision",
            "143",
            Some((false, "null")),
            mixed.clone(),
        ),
        (
            "a runner whose write of a case's progress line failed, with that case as its failure",
            "120",
            Some((true, unwritten)),
            stream.to_owned(),
        ),
        (
            "a runner whose write to a stream failed ahead of its results",
            "120",
            None,
            stream.to_owned(),
        ),
    ];
    for (shows, exit, results, wanted) in rows {
        let mut set = alone();
        set.write("quint.exit", format!("{exit}\n"));
        match results {
            Some((stated, failure)) => {
                set.results(&["failure"], failure);
                if !stated {
                    set.results(&["revision"], &earlier);
                }
            }
            None => set.remove("results.json"),
        }
        let (found, read) = set.judged();
        assert_eq!(set.worded(found.expect_err(shows)), wanted, "{shows}");
        let reads = match results {
            Some(_) => "argv exit results",
            None => "argv exit",
        };
        assert_eq!(read, reads, "{shows}");
    }
}

/// A shard that failed or was interrupted is held to the join's run and attempt and, under a host
/// run, to the window of its start wherever its runner wrote `results.json`, ahead of the use of
/// the failure those results name. Each of three shards holds results that the judgment refuses
/// behind an exit of 0: results of another attempt of the GitHub run, results of another host run,
/// and a host shard's start a second ahead of its window. With the runner's exit 1 and a named
/// failure, and with the exit 124, the shard ends in the refusal of the exit 0. The control is the
/// GitHub shard whose results are the join's own run's: it ends as the mismatch of the named case
/// and as the incomplete refusal. A judgment that compares the results of a failed or an
/// interrupted shard with the judged revision alone ends each of the three shards as the control
/// ends.
#[test]
fn a_failed_or_an_interrupted_shard_is_held_to_the_join_s_run_and_start_by_its_results() {
    type Edit<'e> = (&'e [&'e str], &'e str);
    let refused = r#"{"case": "made-a", "reason": "its outcome"}"#;
    let run = "refused: Quint shard 1's results record another run or attempt";
    let started = format!(
        "refused: Quint shard 1's runner started at 2026-12-04T11:18:06+00:00, outside the 600 \
         minutes behind the second its run's name {HOST} states and the 5-minute clock slack"
    );
    let attempt: Edit = (&["ci", "GITHUB_RUN_ATTEMPT"], r#""2""#);
    let host: Edit = (
        &["host"],
        r#"{"QUINT_HOST_RUN": "host-20261204T112307Z-00000000"}"#,
    );
    let early: Edit = (&["date"], r#""2026-12-04T11:18:06+00:00""#);
    // What the row shows, the join's run, and where the shard's results are another run's or
    // start ahead of the window, the change of them with the refusal behind an exit of 0.
    type Shard<'e> = (&'e str, Variables, Option<(Edit<'e>, &'e str)>);
    let rows: [Shard<'_>; 4] = [
        (
            "a GitHub shard's results of the join's own run",
            GITHUB,
            None,
        ),
        (
            "results of another attempt of the GitHub run",
            GITHUB,
            Some((attempt, run)),
        ),
        ("results of another host run", HOSTED, Some((host, run))),
        (
            "a start a second ahead of the window",
            HOSTED,
            Some((early, &started)),
        ),
    ];
    for (shows, variables, other) in rows {
        if let Some(((path, value), wanted)) = other {
            let ended = unjudged(shard_with_given_cases(variables), |set| {
                set.results(path, value)
            });
            assert_eq!(ended, wanted, "{shows}, exit 0");
        }
        for (exit, failure) in [("1", refused), ("124", "null")] {
            let label = format!("{shows}, exit {exit}");
            let mut set = shard_with_given_cases(variables);
            set.write("quint.exit", format!("{exit}\n"));
            set.results(&["failure"], failure);
            if let Some(((path, value), _)) = other {
                set.results(path, value);
            }
            let (found, read) = set.judged();
            let found = set.worded(found.expect_err(&label));
            let wanted = match (other, exit) {
                (Some((_, wanted)), _) => wanted,
                (None, "1") => {
                    "mismatch: the runner exited 1: it refused made-a by its outcome: its outcome"
                }
                (None, _) => "interrupted: the run was interrupted (exit 124)",
            };
            assert_eq!(found, wanted, "{label}");
            assert_eq!(read, "argv exit results", "{label}");
        }
    }
}

/// The bounds stand in name order whatever the order of the case set, and a shard gives the digest of
/// its logs' digests.
#[test]
fn a_credited_case_set_gives_its_bounds_in_name_order_and_a_shard_s_log_digest() {
    let typecheck = r#"{"command": "typecheck", "seconds": 1.5, "constants": {"N": 2}}"#;
    let tlc =
        r#"{"command": "tlc", "seconds": 1.5, "constants": {"N": 2}, "distinct": 7, "depth": 4}"#;
    let credited = |set: &Set| {
        let (outcomes, read) = set.judged();
        assert_eq!(read, "argv exit results");
        let outcomes = outcomes.unwrap_or_else(|error| panic!("{}", set.worded(error)));
        let bounds = json::line(&Value::Object(outcomes.bounds().clone()));
        (bounds, outcomes.logs().map(str::to_owned))
    };
    let mut set = alone();
    set.names.reverse();
    let whole = format!(r#"{{"made-a": {typecheck}, "made-b": {typecheck}, "made-t": {tlc}}}"#);
    assert_eq!(credited(&set), (whole.clone(), None));
    let logs = hexdigest(hexdigest(LOG.as_bytes()).repeat(2).as_bytes());
    let part = format!(r#"{{"made-a": {typecheck}, "made-t": {tlc}}}"#);
    for variables in [GITHUB, HOSTED] {
        let mut set = shard_with_given_cases(variables);
        assert_eq!(credited(&set), (part.clone(), Some(logs.clone())));
        set.results(&["runtime"], r#"["\"21.0.1\""]"#);
        assert_eq!(credited(&set).0, part);
    }
    set.pinned = Pinned::Unchecked;
    self::set(&mut set.registry, &["cases"], "");
    set.results(&["revision"], "null");
    set.revision = None;
    assert_eq!(credited(&set).0, whole);
    set.results(&["revision"], "");
    assert_eq!(credited(&set).0, whole);
}

#[test]
fn a_results_record_that_cannot_be_read_is_a_tool_failure() {
    let lead = "refused: unreadable {dir}/results.json: ";
    for (text, words) in [
        (None, "No such file or directory (os error 2)"),
        (Some("[]"), "the JSON root is not an object"),
        (
            Some(r#"{"quint": 1, "quint": 2}"#),
            "the object repeats ['quint']",
        ),
    ] {
        let set = alone();
        match text {
            None => set.remove("results.json"),
            Some(text) => set.write("results.json", text),
        }
        let (found, read) = set.judged();
        assert_eq!(
            set.worded(found.expect_err("no record")),
            format!("{lead}{words}")
        );
        assert_eq!(read, "argv exit");
    }
    let set = alone();
    set.link("results.json");
    let (found, read) = set.judged();
    let linked = format!("{lead}results.json is a symbolic link");
    assert_eq!(set.worded(found.expect_err("a linked record")), linked);
    assert_eq!(read, "argv exit");
}

/// The record is held to these in this order: the revision, a shard's run, a host shard's start, its
/// failure, its completion, the worktree, the JDK, Quint and the case set. Each row holds a breach
/// of the check it names and, where one is written, a breach of the next.
#[test]
fn the_first_breach_of_a_results_record_ends_its_judgment() {
    let judged = "f".repeat(40);
    let results = |set: Set, edits: &[(&[&str], &str)]| {
        unjudged(set, |set| {
            for (path, value) in edits {
                set.results(path, value);
            }
        })
    };
    type Edit<'e> = (&'e [&'e str], &'e str);
    let failure: Edit = (&["failure"], r#"{"case": "x"}"#);
    let earlier = format!("\"{EARLIER}\"");
    let mixed =
        format!("refused: runner revision '{EARLIER}' differs from receipt revision '{judged}'");
    assert_eq!(
        results(alone(), &[(&["revision"], &earlier), failure]),
        mixed
    );
    let mut unstated = alone();
    unstated.revision = None;
    let sentence =
        format!("refused: runner revision '{judged}' differs from receipt revision None");
    assert_eq!(results(unstated, &[]), sentence);

    let run = "refused: Quint shard 1's results record another run or attempt";
    let late: Edit = (&["date"], r#""2026-12-05T11:23:07+00:00""#);
    let other = r#"{"QUINT_HOST_RUN": "host-20261204T112307Z-00000000"}"#;
    assert_eq!(
        results(shard_with_given_cases(HOSTED), &[(&["host"], other), late]),
        run
    );
    assert_eq!(
        results(shard_with_given_cases(HOSTED), &[(&["host"], "")]),
        run
    );
    let attempt: Edit = (&["ci", "GITHUB_RUN_ATTEMPT"], r#""4""#);
    assert_eq!(
        results(shard_with_given_cases(GITHUB), &[attempt, failure]),
        run
    );
    let github = r#"{"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}"#;
    assert_eq!(
        results(shard_with_given_cases(HOSTED), &[(&["ci"], github)]),
        run
    );
    let host = format!(r#"{{"QUINT_HOST_RUN": "{HOST}"}}"#);
    assert_eq!(
        results(shard_with_given_cases(GITHUB), &[(&["host"], &host)]),
        run
    );
    let started = format!(
        "refused: Quint shard 1's runner started at 2026-12-05T11:23:07+00:00, outside the 600 minutes \
         behind the second its run's name {HOST} states and the 5-minute clock slack"
    );
    assert_eq!(
        results(shard_with_given_cases(HOSTED), &[late, failure]),
        started
    );
    let undated =
        "refused: Quint shard 1's results record the start None, no time with a UTC offset";
    assert_eq!(
        results(shard_with_given_cases(HOSTED), &[(&["date"], "")]),
        undated
    );
    let mut github = shard_with_given_cases(GITHUB);
    github.results(&["date"], "");
    assert!(
        github.judged().0.is_ok(),
        "a GitHub shard's start is unread"
    );

    let incomplete = "mismatch: the runner's record is incomplete";
    let dirty = "mismatch: the runner ran on a worktree with modified tracked files: ";
    let java = "refused: the runner ran under ";
    let quint = "refused: the runner ran quint ";
    let partial: Edit = (&["complete"], "false");
    let modified: Edit = (&["dirty"], r#"[" M x"]"#);
    let jdk: Edit = (&["runtime"], r#""openjdk 21.0.1""#);
    let older: Edit = (&["quint"], r#""0.32.0""#);
    let none: Edit = (&["results"], "");
    for (edits, wanted) in [
        (
            &[failure, partial][..],
            "mismatch: the runner's record names a failure: {'case': 'x'}".into(),
        ),
        (
            &[(&["failure"], "false")],
            "mismatch: the runner's record names a failure: False".into(),
        ),
        (
            &[(&["failure"], r#"["x"]"#), partial],
            "mismatch: the runner's record names a failure: ['x']".into(),
        ),
        (&[partial, modified], incomplete.into()),
        (&[(&["complete"], "1")], incomplete.into()),
        (&[(&["complete"], "")], incomplete.into()),
        (&[modified, jdk], format!("{dirty}[' M x']")),
        (&[(&["dirty"], "")], format!("{dirty}None")),
        (&[(&["dirty"], "false")], format!("{dirty}False")),
        (
            &[jdk, older],
            format!("{java}'openjdk 21.0.1', declared java 21.0.1"),
        ),
        (
            &[(&["runtime"], "")],
            format!("{java}None, declared java 21.0.1"),
        ),
        (
            &[(&["runtime"], r#"["21.0.1"]"#)],
            format!("{java}['21.0.1'], declared java 21.0.1"),
        ),
        (&[older, none], format!("{quint}'0.32.0', declared 0.33.0")),
        (&[(&["quint"], "")], format!("{quint}None, declared 0.33.0")),
    ] {
        assert_eq!(results(alone(), edits), wanted, "{edits:?}");
    }
    for runtime in ["null", "5"] {
        let ended = results(alone(), &[(&["runtime"], runtime)]);
        assert!(ended.starts_with("type: "), "{ended}");
    }
}

/// Two results of one name, a result of a case outside the set and a case without a result are one
/// refusal, which names the last two.
#[test]
fn results_that_miss_add_or_repeat_a_case_are_a_tool_failure() {
    let refused = |results: &str| unjudged(alone(), |set| set.results(&["results"], results));
    let miss = |missing: &str, added: &str| {
        format!("refused: the results miss {missing}, add {added} or repeat a case")
    };
    let all = "['made-a', 'made-b', 'made-t']";
    let own = r#"{"case": "made-a"}, {"case": "made-b"}, {"case": "made-t"}"#;
    for (results, wanted) in [
        (
            format!("[{own}, {{\"case\": \"made-a\"}}]"),
            miss("[]", "[]"),
        ),
        (format!("[{own}, {{\"case\": \"x\"}}]"), miss("[]", "['x']")),
        (
            r#"[{"case": "made-b"}, {}, {"case": 5}]"#.into(),
            miss("['made-a', 'made-t']", "['5', 'None']"),
        ),
        ("[]".into(), miss(all, "[]")),
        (r#""""#.into(), miss(all, "[]")),
        ("{}".into(), miss(all, "[]")),
    ] {
        assert_eq!(refused(&results), wanted, "{results}");
    }
    assert_eq!(
        unjudged(alone(), |set| set.results(&["results"], "")),
        miss(all, "[]")
    );
    for results in [r#""x""#, r#"{"x": 1}"#, "5", "null", "[5]"] {
        let ended = refused(results);
        assert!(ended.starts_with("type: "), "{results}: {ended}");
    }
    let mut twice = alone();
    twice.names.push("made-a");
    let (found, _) = twice.judged();
    assert_eq!(
        twice.worded(found.expect_err("a name stands twice")),
        miss("[]", "[]")
    );
}

/// The first case in name order whose pin or result fails decides, and its files lie in the
/// evidence's own directory where its command names the producer's.
#[test]
fn the_first_case_in_name_order_that_fails_ends_the_judgment() {
    let logs = |name: &str| {
        format!("mismatch: {name}: raw evidence refused: {name} logs no typecheck of made.qnt")
    };
    for (names, first) in [
        (&["made-b", "made-a"][..], "made-a"),
        (&["made-b"], "made-b"),
    ] {
        let refused = unjudged(alone(), |set| {
            set.names.reverse();
            for name in names {
                set.write(&format!("quint/{name}/quint.log"), "no outcome\n");
            }
        });
        assert_eq!(refused, logs(first));
    }
    let refused = unjudged(shard_with_given_cases(HOSTED), |set| {
        set.write("quint/made-t/quint.log", "no outcome\n");
    });
    assert_eq!(refused, logs("made-t"));
    let linked = unjudged(shard_with_given_cases(HOSTED), |set| {
        set.link("quint/made-a/quint.log")
    });
    assert_eq!(
        linked,
        "refused: made-a: a case artifact contains a symbolic link"
    );
    for (path, value, wanted) in [
        (&["cases"][..], "", "key: 'cases'"),
        (&["cases", "made-b"], "", "key: 'made-b'"),
        (&["cases"], "[]", "type: "),
        (
            &["cases", "made-t"],
            "[]",
            "type: 'list' object is not subscriptable",
        ),
        (
            &["cases", "made-t", "distinct"],
            "8",
            "mismatch: made-t's quint.log records 7 distinct states, the registry pins 8",
        ),
    ] {
        let refused = unjudged(alone(), |set| self::set(&mut set.registry, path, value));
        assert!(refused.starts_with(wanted), "{path:?}: {refused}");
    }
    let mut unread = alone();
    self::set(&mut unread.registry, &["cases", "made-a"], "[]");
    assert!(unread.judged().0.is_ok(), "a typecheck's pin is unread");
}

/// A passing TLC case's check reads its pin's `distinct`, so a pin of another type than an object
/// or a null is `Error::Type` for that case alone; for a typecheck the pin is unread.
#[test]
fn a_pin_that_is_no_object_is_a_type_error_for_a_passing_tlc_case_alone() {
    let mut fields = CaseFields::new("counted");
    fields.invariant = Some("Safe".to_owned());
    let tlc = Case::try_from(fields.clone()).expect("a TLC case validates");
    fields.expected = Expected::Violation;
    let violation = Case::try_from(fields.clone()).expect("a violation validates");
    (fields.expected, fields.command) = (Expected::Ok, Command::Typecheck);
    let typecheck = Case::try_from(fields).expect("a typecheck case validates");
    let listed = Value::Array(Vec::new());
    assert!(matches!(pin_of(&tlc, &listed), Err(Error::Type(_))));
    assert!(matches!(pin_of(&violation, &listed), Ok(None)));
    assert!(matches!(pin_of(&typecheck, &listed), Ok(None)));
    assert!(matches!(pin_of(&tlc, &Value::Null), Ok(None)));
    let entry = Value::Object(Object::new());
    assert!(matches!(pin_of(&tlc, &entry), Ok(Some(_))));
}

#[test]
fn a_path_recorded_again_holds_the_later_reads_digest() {
    let (argv, exit) = (Path::new("quint.argv"), Path::new("quint.exit"));
    let mut reads = Reads::new();
    assert_eq!(reads.digest(argv), None);
    reads.record(argv, "first");
    assert_eq!(reads.digest(argv), Some("first"));
    assert_eq!(reads.digest(exit), None);
    reads.record(argv, "second");
    assert_eq!(reads.digest(argv), Some("second"));
    let mut once = Reads::new();
    once.record(argv, "second");
    assert_eq!(reads, once);
}

/// Under a thread limit of 16,384 bytes the reservation for a lane file of 65,536 bytes fails, and
/// `run_checks` returns that `Error::Os` of kind `OutOfMemory` with no system error code. With no
/// limit, `run_checks` reads the same file and reports its content as a tool failure.
#[test]
fn a_failed_reservation_for_a_lane_file_is_returned_unwrapped() {
    for (name, exit, lead) in [
        ("quint.argv", "0", ARGV),
        (
            "quint.exit",
            "0",
            "refused: the lane recorded no runner command or exit: ",
        ),
        (
            "results.json",
            "1",
            "refused: unreadable {dir}/results.json: ",
        ),
    ] {
        let set = alone();
        set.write("quint.exit", exit);
        crate::fixtures::fits(65_536).expect("the soft RLIMIT_FSIZE admits the file");
        set.write(name, [b'1'; 65_536]);
        let limited = {
            let listing = set.built.listing();
            let mut record = set.record.clone();
            let models = with_judge(&listing);
            record.insert("models", Value::Object(models));
            let (evidence, mut reads) = (set.at(""), Reads::new());
            crate::heap::limited(16_384, || {
                run_checks(
                    (&set.registry, ""),
                    &evidence,
                    &record,
                    &set.names,
                    None,
                    Ok(&listing),
                    &set.directory,
                    &mut reads,
                )
            })
        };
        assert!(
            matches!(&limited, Err(Error::Os(error))
                if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()),
            "{name}: {limited:?}"
        );
        let (read, _) = set.checks();
        let refused = set.worded(read.expect_err("the content is refused"));
        assert!(refused.starts_with(lead), "{name}: {refused}");
    }
}

#[test]
fn a_nul_in_the_evidence_directory_is_the_tool_failure_of_the_lane_files() {
    let mut set = alone();
    set.below = "evi\0dence".to_owned();
    let (found, read) = set.checks();
    let sentence = "refused: the lane recorded no runner command or exit: embedded null byte";
    assert_eq!(set.worded(found.expect_err("a NUL")), sentence);
    assert_eq!(read, "");
}
