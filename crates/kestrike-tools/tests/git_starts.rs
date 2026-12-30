//! Each `Command::new` of the crate's sources stands in a listed function.
//!
//! A start that hands in the child's environment and names its program by a bare name goes
//! through `process::spawned`, which `git::spawned` calls, so one list of candidates spells every
//! such start; [`MAKERS`] names the starts behind a hook, the starts by a path and the
//! starts that keep the standard library's search. The test matches the
//! source tokens of the Rust files Git tracks under `src/` whose names end neither in `_tests.rs`
//! nor in `/tests.rs`, across all `cfg` branches. It holds each function that names
//! `Command::new` to a row of [`MAKERS`], and each row to a function that names it. Inside the
//! arguments of a call of `spawned` or `git_spawned` it rejects each call of a `spawn`, `output`,
//! `status` or `exec` method, of a method that sets a command's `arg0` or clears its
//! environment, and of a method that registers a hook (`pre_exec`, `before_exec`) or sets a user
//! id, a group id, supplementary groups or a root directory. A method of the first group starts
//! or replaces the process ahead of the shared start, and a method of the second overwrites what
//! the start prepared. The standard library forks for a
//! hook and for each of those four settings. `create_pidfd` and `setsid` are unstable methods
//! that require nightly feature gates. On the pinned stable toolchain, [`BARRED`] covers the
//! fork-triggering settings a source can call. The test matches the
//! method name for every receiver, with or without the `r#` of a raw identifier, and reads the
//! arguments as written, so settings held in a closure that the call names are outside it. It
//! rejects a `use` item that
//! renames `Command` or takes every name of `std::process`. The test recognizes a method call
//! with or without explicit type arguments, as in `arg0::<&str>(`. The module is built on Linux,
//! as its tokenizer is.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::host_stop_controller::script::{Token, tokens};

/// Each function that names `Command::new`, by its file and its name.
const MAKERS: &[(&str, &str)] = &[
    // `started_by` passes `program` to `settled` on the `exec_last` path and passes each candidate path to `settled` inside `tried`.
    ("src/process.rs", "started_by"),
    // `prepared` builds the command that a target other than Linux starts.
    ("src/git.rs", "prepared"),
    // `spawned` constructs the Quint command on targets other than Linux.
    ("src/fixtures/quint.rs", "spawned"),
    // These go through the standard library's own start with the inherited environment, so the
    // standard library searches `PATH` for a bare program name.
    ("src/fis_controller/aws.rs", "child"),
    ("src/guest_binder/check.rs", "version"),
    ("src/plants_due.rs", "git"),
    ("src/plants_due.rs", "named"),
    // `probe` starts the command of `lane-probe` with the tool's environment, unchanged.
    ("src/tools/lane_probe/command.rs", "probe"),
    ("src/tools/suite_with_selection/calls.rs", "cargo"),
    ("src/tools/suite_with_selection/mod.rs", "architecture"),
    // `started` starts `pkg-config` through the standard library's own start, in an emptied
    // environment that holds the caller's `PATH` and the two search path variables, so the
    // standard library searches that `PATH` for the bare program name.
    ("src/tools/native_install/reader.rs", "started"),
    // These register `exec_last` last, behind a hook of their own where they have one.
    ("src/bounded_start.rs", "spawned"),
    ("src/chaos_harness/judging.rs", "started"),
    ("src/chaos_harness/reach.rs", "run"),
    ("src/chaos_harness/stopper.rs", "run"),
    ("src/chaos_replay/receipt.rs", "started"),
    ("src/fis_controller/lane_case.rs", "start"),
    ("src/guest_binder/supervise.rs", "start"),
    ("src/hardware_run/controller.rs", "start"),
    ("src/hardware_run/sweep.rs", "start"),
    ("src/peak_rss/run.rs", "start"),
    ("src/plants/child.rs", "logged"),
    ("src/red_green/legs.rs", "run_leg"),
    ("src/test_run/supervise.rs", "start_session"),
    ("src/tools/lane_quarantine/host.rs", "defaulted"),
    ("src/tools/lane_supervise/supervise.rs", "launched"),
    ("src/tools/mutants_diff/process.rs", "supervise"),
    ("src/tools/native_install/cleared.rs", "cleared"),
    ("src/tools/pre_push_checks/worktree.rs", "checks_in"),
    // `prepared` makes the command of a fence row's string, which `ran` starts with the tool's
    // environment, unchanged.
    ("src/tools/probe_fence.rs", "prepared"),
    ("src/tools/reach_measure/hold.rs", "held"),
    ("src/tools/suite_with_selection/runner.rs", "entered"),
    ("src/tools/weaken_orderings/execute.rs", "supervised"),
    ("src/tools/weaken_orderings/run.rs", "differs"),
    ("src/tools/weaken_orderings/run.rs", "run"),
    ("src/tools/weaken_orderings/runner.rs", "check_configs"),
    ("src/tools/weaken_orderings/runner.rs", "git"),
    ("src/tools/weaken_orderings/runner.rs", "new"),
    // These name their program by a path: one `host_stop::find` selected, the test executable's
    // own, or a fixed one.
    (
        "src/heap.rs",
        "a_refused_nested_retry_scope_leaves_the_outer_scope_as_it_stood",
    ),
    (
        "src/hit_gate/replay_support.rs",
        "every_recorded_seam_row_is_used",
    ),
    ("src/host_stop/launch.rs", "command"),
    // `real_git` asks `/bin/sh`, by its path, where the fixture's environment finds Git.
    ("src/measurement_frame/tracked_tree.rs", "real_git"),
    (
        "src/restart/guard.rs",
        "a_run_s_working_directory_may_gain_a_profile_file_and_no_other_entry",
    ),
    ("src/restart/guard.rs", "passes_under"),
    ("src/restart/guard.rs", "ran"),
    (
        "src/restart/mod.rs",
        "a_bounded_child_reads_the_null_device_whatever_standard_input_its_command_named",
    ),
    (
        "src/restart/mod.rs",
        "a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child",
    ),
    (
        "src/restart/mod.rs",
        "a_start_holds_its_token_until_a_claim_and_its_directory_goes_on_drop",
    ),
    ("src/restart/mod.rs", "quiet"),
    (
        "src/restart/mod.rs",
        "red_green_frames_the_outcome_libtest_writes_under_a_padded_reset_and_under_the_8_bit_csi",
    ),
    (
        "src/restart/mod.rs",
        "red_green_keeps_the_line_an_uncaptured_child_prints_behind_the_opening_of_its_result_line",
    ),
    (
        "src/restart/mod.rs",
        "sigchld_set_changes_the_action_only_behind_a_claim_of_started_alone",
    ),
    // `launch` builds an `/usr/bin/env` command for the executable named by `--fio`.
    ("src/tools/measure_judge.rs", "launch"),
    ("src/tools/measure_host/run/command.rs", "listed"),
    ("src/tools/measure_raw/disk/spdk.rs", "bind_once"),
    ("src/tools/measure_raw/disk/spdk.rs", "release"),
    ("src/tools/measure_trace/linux/evidence.rs", "head"),
    ("src/tools/measure_trace/linux/evidence.rs", "tree"),
    ("src/tools/measure_trace/linux/trace.rs", "traced"),
    (
        "src/tools/no_python/tree.rs",
        "a_refused_copy_of_a_line_of_the_second_read_is_the_cause_of_a_commit_s_lists",
    ),
    ("src/verify_receipts/starts.rs", "run"),
];

fn ident(token: Option<&Token>, name: &str) -> bool {
    matches!(token, Some(Token::Ident(found)) if found == name)
}

fn punct(token: Option<&Token>, c: char) -> bool {
    token == Some(&Token::Punct(c))
}

/// `close` gives the index of the `)` that closes the `(` at `open`, or the end of `t`.
fn close(t: &[Token], open: usize) -> usize {
    let mut depth = 0_usize;
    for at in open..t.len() {
        if punct(t.get(at), '(') {
            depth += 1;
        } else if punct(t.get(at), ')') {
            depth -= 1;
            if depth == 0 {
                return at;
            }
        }
    }
    t.len()
}

/// The test rejects calls with these names inside the arguments of `spawned` and of
/// `git_spawned`, regardless of the receiver.
const BARRED: [&str; 12] = [
    "spawn",
    "output",
    "status",
    "exec",
    "arg0",
    "env_clear",
    "pre_exec",
    "before_exec",
    "uid",
    "gid",
    "groups",
    "chroot",
];

/// `argued` holds where an argument list follows the name at `at`, directly or behind explicit
/// type arguments, as in `arg0::<&str>(`.
fn argued(t: &[Token], at: usize) -> bool {
    let mut next = at + 1;
    if punct(t.get(next), ':') && punct(t.get(next + 1), ':') && punct(t.get(next + 2), '<') {
        let mut depth = 0_usize;
        next += 2;
        while next < t.len() {
            if punct(t.get(next), '<') {
                depth += 1;
            } else if punct(t.get(next), '>') && !punct(t.get(next - 1), '-') {
                depth -= 1;
            }
            next += 1;
            if depth == 0 {
                break;
            }
        }
    }
    punct(t.get(next), '(')
}

/// `ahead` gives the token in front of the name at `at`, in front of its `r#` where the name is
/// written as a raw identifier.
fn ahead(t: &[Token], at: usize) -> Option<&Token> {
    let raw = at >= 2 && punct(t.get(at - 1), '#') && ident(t.get(at - 2), "r");
    t.get(at.checked_sub(if raw { 3 } else { 1 })?)
}

/// `process::session` registers a `pre_exec` hook on its command. The test rejects each bare or
/// path-qualified `session` call in the arguments to `spawned` or `git_spawned`.
const SESSION: &str = "session";

fn barred(t: &[Token], at: usize) -> bool {
    let method = punct(ahead(t, at), '.') || punct(ahead(t, at), ':');
    let named = |names: &[&str]| names.iter().any(|name| ident(t.get(at), name));
    (named(&[SESSION, "closed_above_2"]) || method && named(&BARRED)) && argued(t, at)
}

/// `functions` gives each function of `t` as its name and the range of its tokens, from its `fn`
/// to the next function's.
fn functions(t: &[Token]) -> Vec<(&str, std::ops::Range<usize>)> {
    let starts: Vec<(usize, &str)> = (0..t.len())
        .filter(|&at| ident(t.get(at), "fn"))
        .filter_map(|at| match t.get(at + 1) {
            Some(Token::Ident(name)) => Some((at, name.as_str())),
            _ => None,
        })
        .collect();
    let ends = starts.iter().skip(1).map(|(at, _)| *at).chain([t.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|((at, name), end)| (*name, *at..end))
        .collect()
}

/// `named` holds at the `Command` of `Command::new`.
fn named(t: &[Token], at: usize) -> bool {
    ident(t.get(at), "Command")
        && punct(t.get(at + 1), ':')
        && punct(t.get(at + 2), ':')
        && ident(t.get(at + 3), "new")
}

/// `refusals` names each function of `sources` outside [`MAKERS`] that names `Command::new`,
/// each file that names it outside a function, each call of a [`BARRED`] method inside the
/// arguments of a call of `spawned` or of `git_spawned`, and each `use` item that renames `Command` or takes every
/// name of `std::process`.
fn refusals(sources: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in sources {
        let t = tokens(text);
        let functions = functions(&t);
        for at in (0..t.len()).filter(|&at| named(&t, at)) {
            let holder = functions.iter().find(|(_, range)| range.contains(&at));
            match holder {
                Some((name, _)) if MAKERS.contains(&(path.as_str(), *name)) => {}
                Some((name, _)) => found.push(format!("{path}: {name} makes a command")),
                None => found.push(format!("{path}: a command is made outside a function")),
            }
        }
        for at in 1..t.len() {
            let call = (ident(t.get(at), "spawned") || ident(t.get(at), "git_spawned"))
                && punct(t.get(at + 1), '(')
                && !ident(ahead(&t, at), "fn");
            if call && (at + 2..close(&t, at + 1)).any(|inside| barred(&t, inside)) {
                found.push(format!(
                    "{path}: a start's settings start or rebuild a command"
                ));
            }
        }
        for at in (0..t.len()).filter(|&at| ident(t.get(at), "use")) {
            let end = (at..t.len())
                .find(|&end| punct(t.get(end), ';'))
                .unwrap_or(t.len());
            let has = |word: &str| (at..end).any(|at| ident(t.get(at), word));
            let all = (at..end).any(|at| punct(t.get(at), '*'));
            if has("Command") && has("as") || has("process") && has("std") && all {
                found.push(format!("{path}: a use item hides the name of Command"));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// `stale` names each row of [`MAKERS`] whose function names no `Command::new` in `sources`.
fn stale(sources: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for &(file, name) in MAKERS {
        let held = sources.iter().any(|(path, text)| {
            if path != file {
                return false;
            }
            let t = tokens(text);
            functions(&t)
                .into_iter()
                .any(|(function, mut range)| function == name && range.any(|at| named(&t, at)))
        });
        if !held {
            found.push(format!("{file}: {name} is listed and makes no command"));
        }
    }
    found
}

/// `tracked` reads each Rust file Git tracks under `src/` of the package whose name ends neither in
/// `_tests.rs` nor in `/tests.rs`, as its path below the package and its text. The listing's Git
/// runs under `crate::restart::bounded` with a limit of two minutes, which that function compares
/// with the clock once `spawn` has returned.
fn tracked() -> Vec<(String, String)> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut git = Command::new("git");
    git.args(["ls-files", "-z", "--", "src"])
        .current_dir(package);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let listed = crate::restart::bounded(git, Duration::from_secs(120));
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    String::from_utf8(listed.stdout)
        .expect("the tracked paths are UTF-8")
        .split('\0')
        .filter(|path| path.ends_with(".rs"))
        .filter(|path| !path.ends_with("_tests.rs") && !path.ends_with("/tests.rs"))
        .map(|path| {
            let text = std::fs::read_to_string(package.join(path)).expect("the source reads");
            (path.to_owned(), text)
        })
        .collect()
}

#[test]
fn each_command_stands_in_a_listed_function_and_a_start_s_settings_start_none() {
    let sources = tracked();
    assert!(
        sources.iter().any(|(path, _)| path == "src/process.rs"),
        "the listing holds the module of the start"
    );
    assert_eq!(refusals(&sources), Vec::<String>::new());
    assert_eq!(stale(&sources), Vec::<String>::new());
    assert_eq!(
        stale(&[]).len(),
        MAKERS.len(),
        "each row is stale with no source"
    );
    let unmade = [(
        "src/process.rs".to_owned(),
        "fn started_by() { started(); }".to_owned(),
    )];
    assert!(
        stale(&unmade)
            .contains(&"src/process.rs: started_by is listed and makes no command".to_owned()),
        "a listed function that makes no command is stale"
    );
    let planted = |path: &str, text: &str| refusals(&[(path.to_owned(), text.to_owned())]);
    for text in [
        "fn started() { let mut git = Command::new(\"git\"); git.spawn(); }",
        "fn started() { let mut git = std::process::Command::new(\"git\"); git.output(); }",
        "fn started() { let make = Command::new; make(\"git\").status(); }",
        "fn started() { [\"git\"].map(Command::new); }",
    ] {
        assert_eq!(
            planted("src/planted.rs", text),
            ["src/planted.rs: started makes a command"],
            "{text}"
        );
    }
    assert_eq!(
        planted("src/planted.rs", "static GIT: Maker = Command::new;"),
        ["src/planted.rs: a command is made outside a function"]
    );
    assert_eq!(
        planted(
            "src/process.rs",
            "fn started_by() { Command::new(\"x\"); }\nfn other() { Command::new(\"y\"); }"
        ),
        ["src/process.rs: other makes a command"],
        "a listed function passes and its neighbour does not"
    );
    for inside in [
        "git.args(a); git.spawn()?; Ok(())",
        "git.args(a).output()?; Ok(())",
        "Command::status(git)?; Ok(())",
        "git.arg0(\"other\"); Ok(())",
        "git.arg0::<&str>(\"other\"); Ok(())",
        "git.env_clear(); Ok(())",
        "unsafe { git.pre_exec(|| Ok(())) }; Ok(())",
        "unsafe { git.before_exec(|| Ok(())) }; Ok(())",
        "git.uid(0); Ok(())",
        "git.r#uid(0); Ok(())",
        "git.gid(0); Ok(())",
        "git.groups(&[0]); Ok(())",
        "git.chroot(\"/\"); Ok(())",
        "Err(git.exec())",
        "Err(CommandExt::exec(git))",
        "Err(CommandExt::r#exec(git))",
        "process::session(git); Ok(())",
        "session(git); Ok(())",
        "closed_above_2(git); Ok(())",
    ] {
        let text = format!("fn started() {{ git::spawned(&e, \"git\", |git| {{ {inside} }}); }}");
        assert_eq!(
            planted("src/planted.rs", &text),
            ["src/planted.rs: a start's settings start or rebuild a command"],
            "{inside}"
        );
    }
    for inside in [
        "git.args(a).spawn()?; Ok(())",
        "git.env_clear(); Ok(())",
        "unsafe { git.before_exec(|| Ok(())) }; Ok(())",
        "git.uid(0); Ok(())",
        "git.gid(0); Ok(())",
        "Err(git.exec())",
        "Err(CommandExt::exec(git))",
        "process::session(git); Ok(())",
    ] {
        for start in [
            "git::git_spawned(&e, ",
            "git_spawned(environ, ",
            "git::r#git_spawned(&e, ",
        ] {
            let text = format!("fn started() {{ {start}|git| {{ {inside} }}); }}");
            assert_eq!(
                planted("src/planted.rs", &text),
                ["src/planted.rs: a start's settings start or rebuild a command"],
                "{text}"
            );
        }
    }
    let wrapped = "fn started() { git::git_spawned(&e, |git| { git.args(a).stdin(Stdio::null()); Ok(()) }); }";
    assert_eq!(planted("src/planted.rs", wrapped), Vec::<String>::new());
    let settings = "fn started() { crate::process::spawned(p, &e, &mut |git| { git.args(a).env(\"A\", \"1\").current_dir(d); Ok(()) })?.wait_with_output(); }";
    assert_eq!(planted("src/planted.rs", settings), Vec::<String>::new());
    let hooked = "fn started() { process::spawned_hooked(p, &e, o, &mut |git| { process::session(git); Ok(()) }); }";
    assert_eq!(
        planted("src/planted.rs", hooked),
        Vec::<String>::new(),
        "the launcher for a command with a hook takes a session"
    );
    for defined in [
        "fn spawned(set: [u8; a.status()]) {}",
        "fn r#spawned(set: [u8; a.status()]) {}",
    ] {
        assert_eq!(
            planted("src/planted.rs", defined),
            Vec::<String>::new(),
            "{defined}"
        );
    }
    for item in [
        "use std::process::Command as Made;",
        "use std::process::{Command as Made, Stdio};",
        "use std::process::*;",
    ] {
        assert_eq!(
            planted("src/planted.rs", item),
            ["src/planted.rs: a use item hides the name of Command"],
            "{item}"
        );
    }
    assert_eq!(
        planted("src/planted.rs", "use std::process::{Command, Stdio};"),
        Vec::<String>::new()
    );
}
