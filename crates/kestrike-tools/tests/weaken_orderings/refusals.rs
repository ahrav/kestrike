//! The run's refusals before any test: the work directory, the checkout's changes against `HEAD`, the
//! copy's catalog, GenMC declaration and Cargo configuration, and a planted file with line endings a text
//! restore changes.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use kestrike_tools::genmc::package_sources;
use kestrike_tools::genmc::read_decoded;
use kestrike_tools::json::{self, Value};
use kestrike_tools::orderings::check::{GENMC, check};
use kestrike_tools::orderings::sites::EXTERNAL;

use super::fixture::*;
use crate::restart::shell_word;

#[test]
fn a_work_directory_inside_the_checkout_or_unusable_is_refused() {
    let fixture = Fixture::new("refused-work");
    fixture.commit();
    let before = status(&fixture.repo);
    symlink(&fixture.repo, fixture.base.join("link")).expect("linked");
    let inside = [
        fixture.repo.join("work"),
        format!("{}/elsewhere/../repo/work", fixture.base.display()).into(),
        fixture.base.join("link/work"),
    ];
    for work in inside {
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(work.clone()),
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{}: {}", work.display(), ran.stderr);
        assert!(
            ran.stderr.contains("lies inside the checkout"),
            "{}",
            ran.stderr
        );
    }
    assert_eq!(status(&fixture.repo), before);
    let full = fixture.base.join("full");
    fs::create_dir(&full).expect("made");
    fs::write(full.join("x"), "x").expect("written");
    let plain = fixture.base.join("plain");
    fs::write(&plain, "x").expect("written");
    let refused = [
        (full.clone(), "is not empty".to_owned()),
        (
            plain.clone(),
            format!("the work directory {} cannot be listed", plain.display()),
        ),
        (
            plain.join("sub"),
            format!(
                "the work directory {} cannot hold the copy",
                plain.join("sub").display()
            ),
        ),
    ];
    for (work, wanted) in refused {
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(work.clone()),
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{}: {}", work.display(), ran.stderr);
        assert!(ran.stderr.contains(&wanted), "{}", ran.stderr);
        assert_eq!(ran.stderr.lines().count(), 1, "{}", ran.stderr);
        assert!(ran.report.is_none());
        assert_eq!(fixture.stub_calls(), Vec::<Value>::new());
    }
    assert!(!fixture.repo.join("work").exists());
}

#[test]
fn a_run_whose_judging_scripts_differ_from_head_is_refused() {
    let fixture = Fixture::new("differ");
    fixture.commit();
    let tracked = [
        "crates/kestrike-tools/src/lib.rs",
        "Cargo.toml",
        ".cargo/config.toml",
        "scripts/tool.sh",
        ".github/workflows/agent-checks.yml",
    ];
    for (index, name) in tracked.iter().enumerate() {
        let mut changed = head_bytes(&fixture.repo, name);
        changed.push(b'\n');
        replace_entry(&fixture.repo, name, &changed);
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(fixture.work(&format!("dirty-{index}"))),
                ..Opts::default()
            },
        );
        restore_entry(&fixture.repo, name);
        assert_eq!(ran.code(), Some(2), "{name}: {}", ran.stderr);
        assert!(
            ran.stderr.contains("differ from HEAD"),
            "{name}: {}",
            ran.stderr
        );
        nothing_ran(&fixture, &ran);
        git(&fixture.repo, &["update-index", "--assume-unchanged", name]);
        replace_entry(&fixture.repo, name, &changed);
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(fixture.work(&format!("marked-{index}"))),
                ..Opts::default()
            },
        );
        let unmark = ["update-index", "--no-assume-unchanged", name];
        git(&fixture.repo, &unmark);
        restore_entry(&fixture.repo, name);
        assert_eq!(ran.code(), Some(2), "{name}: {}", ran.stderr);
        let marked = format!("judged it: the index entry of '{name}' is marked to be skipped\n");
        assert!(ran.stderr.ends_with(&marked), "{name}: {}", ran.stderr);
        nothing_ran(&fixture, &ran);
    }
    let staged = "scripts/tool.sh";
    let changed = [head_bytes(&fixture.repo, staged).as_slice(), b"\n"].concat();
    replace_entry(&fixture.repo, staged, &changed);
    git(&fixture.repo, &["add", staged]);
    for (state, restore) in [("staged", false), ("staged-then-restored", true)] {
        if restore {
            restore_entry(&fixture.repo, staged);
        }
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(fixture.work(state)),
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{state}: {}", ran.stderr);
        assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
        nothing_ran(&fixture, &ran);
    }
    git(&fixture.repo, &["reset", "-q", "--", staged]);
    let stray = fixture.repo.join("crates/kestrike-tools/src/stray.rs");
    replace_entry(&fixture.repo, "crates/kestrike-tools/src/stray.rs", b"");
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("untracked")),
            ..Opts::default()
        },
    );
    fs::remove_file(&stray).expect("removed");
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
    for (index, unread) in ["scripts/rust-lane.sh"].iter().enumerate() {
        let mut changed = head_bytes(&fixture.repo, unread);
        changed.push(b'\n');
        replace_entry(&fixture.repo, unread, &changed);
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(fixture.work(&format!("unread-{index}"))),
                ..Opts::default()
            },
        );
        restore_entry(&fixture.repo, unread);
        assert_eq!(ran.code(), Some(0), "{unread}: {}", ran.stderr);
        assert_eq!(
            results(ran.report(), RUN_FENCE),
            ["survived"; 2],
            "{unread}"
        );
    }
}

/// The launcher's locked build resolves the tool's dependencies from the root `Cargo.lock`.
/// When the working tree's `Cargo.lock` differs from `HEAD`, `run` rejects the start and lists
/// the judging paths before it copies files or starts a lane. An index entry marked
/// assume-unchanged or skip-worktree hides the changed lock from `git status`; `run` rejects
/// that start too and names the entry. With the lock restored and the marks cleared, the run
/// of the same tree completes.
#[test]
fn a_run_whose_cargo_lock_differs_from_head_is_refused() {
    let fixture = Fixture::new("differ-lock");
    fixture.commit();
    let lock = "Cargo.lock";
    let mut changed = head_bytes(&fixture.repo, lock);
    changed.push(b'\n');
    replace_entry(&fixture.repo, lock, &changed);
    let work = fixture.work("dirty-lock");
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(work.clone()),
            ..Opts::default()
        },
    );
    assert!(!work.exists(), "the refused run made its work directory");
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    let refusal = "'.github/workflows/agent-checks.yml', 'Cargo.lock'] differ from HEAD, so the \
                   report's revision would not name the code that judged it";
    assert!(ran.stderr.contains(refusal), "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
    restore_entry(&fixture.repo, lock);
    let marks = [
        ("--assume-unchanged", "--no-assume-unchanged", "assumed"),
        ("--skip-worktree", "--no-skip-worktree", "skipped"),
    ];
    for (mark, unmark, name) in marks {
        git(&fixture.repo, &["update-index", mark, lock]);
        replace_entry(&fixture.repo, lock, &changed);
        let status = git(&fixture.repo, &["status", "--porcelain", "--", lock]);
        assert_eq!(
            status, "",
            "{mark}: the status passes over the changed lock"
        );
        let work = fixture.work(name);
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(work.clone()),
                ..Opts::default()
            },
        );
        git(&fixture.repo, &["update-index", unmark, lock]);
        restore_entry(&fixture.repo, lock);
        assert_eq!(ran.code(), Some(2), "{mark}: {}", ran.stderr);
        let marked = "would not name the code that judged it: the index entry of 'Cargo.lock' is \
                      marked to be skipped\n";
        assert!(ran.stderr.ends_with(marked), "{mark}: {}", ran.stderr);
        assert!(
            !work.exists(),
            "{mark}: the refused run made its work directory"
        );
        nothing_ran(&fixture, &ran);
    }
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("restored-lock")),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(results(ran.report(), RUN_FENCE), ["survived"; 2]);
}

fn started(fixture: &Fixture, name: &str, env: Vec<Setting>) -> Ran {
    let work = Some(fixture.work(name));
    let opts = Opts {
        work,
        env,
        ..Opts::default()
    };
    fixture.run_with(&[RUN_FENCE], opts)
}

/// `GIT_DIR` and `GIT_WORK_TREE` select the clean second checkout. The relative `GIT_INDEX_FILE`
/// selects only its index. The lock of the checkout the run names differs from `HEAD`. `run`
/// refuses each start by the variables' names before any Git call. With no such variable, the same
/// checkout's changed `Cargo.lock` triggers the refusal; restoring the lock lets the run complete.
#[test]
fn a_run_under_a_variable_that_names_another_repository_is_refused() {
    let fixture = Fixture::new("git-variables");
    fixture.commit();
    git(
        &fixture.base,
        &["clone", "-q", "--shared", "repo", "second"],
    );
    let second = fixture.base.join("second");
    let (store, tree) = (second.join(".git"), second.clone());
    let (store, tree) = (
        store.to_str().expect("UTF-8"),
        tree.to_str().expect("UTF-8"),
    );
    let lock = "Cargo.lock";
    let changed = [head_bytes(&fixture.repo, lock).as_slice(), b"\n"].concat();
    replace_entry(&fixture.repo, lock, &changed);
    let rows = [
        (
            "GIT_DIR, GIT_WORK_TREE",
            env(&[("GIT_DIR", store), ("GIT_WORK_TREE", tree)]),
        ),
        (
            "GIT_INDEX_FILE",
            env(&[("GIT_INDEX_FILE", "../second/.git/index")]),
        ),
    ];
    for (names, set) in rows {
        let ran = started(&fixture, names, set);
        assert_eq!(ran.code(), Some(2), "{names}: {}", ran.stderr);
        let refusal = format!(
            "weaken-orderings: {names} would point the run's Git commands at another repository \
             or index; unset them\n"
        );
        assert_eq!(ran.stderr, refusal, "{names}");
        assert!(!fixture.work(names).exists(), "{names}: a work directory");
        nothing_ran(&fixture, &ran);
    }
    let ran = started(&fixture, "unset", vec![]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
    restore_entry(&fixture.repo, lock);
    let ran = started(&fixture, "restored", vec![]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

/// `core.worktree` in the checkout's configuration names the clean second checkout, so the
/// fixture's `git status --porcelain` prints nothing for the changed `Cargo.lock` of the checkout
/// the run names. `run` passes `--work-tree=.` behind `-C` to its two Git calls of the `HEAD`
/// check, which read the named checkout, and refuses the start. With the lock restored the run
/// completes under the same setting.
#[test]
fn a_run_whose_cargo_lock_changed_behind_a_configured_work_tree_is_refused() {
    let fixture = Fixture::new("differ-worktree");
    fixture.commit();
    git(
        &fixture.base,
        &["clone", "-q", "--shared", "repo", "second"],
    );
    let second = fixture.base.join("second");
    let second = second.to_str().expect("UTF-8");
    let lock = "Cargo.lock";
    let recorded = head_bytes(&fixture.repo, lock);
    let changed = [recorded.as_slice(), b"\n"].concat();
    replace_entry(&fixture.repo, lock, &changed);
    let shown = git(&fixture.repo, &["status", "--porcelain", "--", lock]);
    assert_eq!(
        shown, " M Cargo.lock\n",
        "the status names the changed lock"
    );
    git(&fixture.repo, &["config", "core.worktree", second]);
    let hidden = git(&fixture.repo, &["status", "--porcelain", "--", lock]);
    assert_eq!(hidden, "", "the setting hides the changed lock");
    let ran = started(&fixture, "redirected", vec![]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
    assert!(!fixture.work("redirected").exists(), "a work directory");
    nothing_ran(&fixture, &ran);
    fs::write(fixture.repo.join(lock), &recorded).expect("written");
    let ran = started(&fixture, "restored", vec![]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

/// The repository's file-system monitor hook reports no changed path, so the fixture's
/// `git status --porcelain` prints nothing for a changed `Cargo.lock`. `run` turns the monitor
/// off for its Git calls and refuses the start; with the lock restored the run completes.
#[test]
fn a_run_whose_cargo_lock_changed_behind_a_file_system_monitor_is_refused() {
    let fixture = Fixture::new("differ-monitor");
    fixture.commit();
    let hook = fixture.base.join("monitor");
    executable(&hook, "#!/bin/sh\nprintf 'token\\0'\n");
    git(
        &fixture.repo,
        &["config", "core.fsmonitor", &shell_word(&hook)],
    );
    git(&fixture.repo, &["status"]);
    let lock = "Cargo.lock";
    let recorded = head_bytes(&fixture.repo, lock);
    let changed = [recorded.as_slice(), b"\n"].concat();
    replace_entry(&fixture.repo, lock, &changed);
    let hidden = git(&fixture.repo, &["status", "--porcelain"]);
    assert_eq!(hidden, "", "the monitor hides the changed lock");
    let ran = started(&fixture, "monitored", vec![]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
    replace_entry(&fixture.repo, lock, &recorded);
    let ran = started(&fixture, "restored", vec![]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

/// A submodule under `crates/kestrike-tools` stands at another commit than the one `HEAD`
/// records, and `submodule.sub.ignore` is `all`, so the fixture's `git status --porcelain` prints
/// nothing. `run` asks Git for every submodule's state and refuses the start; with the
/// recorded commit checked out the run completes.
#[test]
fn a_run_whose_submodule_under_a_judged_path_moved_is_refused() {
    let fixture = Fixture::new("differ-submodule");
    let path = "crates/kestrike-tools/sub";
    let sub = fixture.repo.join(path);
    fs::create_dir(&sub).expect("made");
    git(&sub, &["init", "-q"]);
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "recorded"]);
    let modules = format!("[submodule \"sub\"]\n\tpath = {path}\n\turl = ./sub\n");
    replace_entry(&fixture.repo, ".gitmodules", modules.as_bytes());
    fixture.commit();
    git(&fixture.repo, &["config", "submodule.sub.ignore", "all"]);
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "moved"]);
    let hidden = git(&fixture.repo, &["status", "--porcelain"]);
    assert_eq!(hidden, "", "the setting hides the moved submodule");
    let ran = started(&fixture, "moved", vec![]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(ran.stderr.contains("differ from HEAD"), "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
    git(&sub, &["reset", "-q", "--hard", "HEAD~1"]);
    let ran = started(&fixture, "recorded", vec![]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

/// The refusal for a marked index entry prints the entry's path as a quoted text with its
/// escapes, so a byte that is no UTF-8 prints apart from U+FFFD, and a line feed prints apart
/// from a backslash before an `n`.
#[test]
fn a_marked_entry_is_named_apart_from_its_look_alike() {
    let fixture = Fixture::new("marked-names");
    let directory = "crates/kestrike-tools";
    let names: [(&[u8], &str); 4] = [
        (b"odd\xff", r"odd\udcff"),
        ("odd\u{fffd}".as_bytes(), "odd\u{fffd}"),
        (b"line\nfeed", r"line\nfeed"),
        (br"line\nfeed", r"line\\nfeed"),
    ];
    let path = |name: &[u8]| Path::new(directory).join(OsStr::from_bytes(name));
    for (name, _) in names {
        fs::File::create_new(fixture.repo.join(path(name))).expect("made");
    }
    fixture.commit();
    for (index, (name, shown)) in names.into_iter().enumerate() {
        let path = path(name);
        let mark = |mark: &'static str| {
            [
                OsStr::new("update-index"),
                OsStr::new(mark),
                path.as_os_str(),
            ]
        };
        git(&fixture.repo, &mark("--assume-unchanged"));
        let ran = started(&fixture, &format!("marked-{index}"), vec![]);
        git(&fixture.repo, &mark("--no-assume-unchanged"));
        assert_eq!(ran.code(), Some(2), "{shown}: {}", ran.stderr);
        let marked =
            format!("it: the index entry of '{directory}/{shown}' is marked to be skipped\n");
        assert!(ran.stderr.ends_with(&marked), "{shown}: {}", ran.stderr);
        nothing_ran(&fixture, &ran);
    }
}

/// `declared_as` adds a case named `name` to the clone's GenMC declaration, with the declaration of
/// `join-production`.
fn declared_as(fixture: &Fixture, name: &str) {
    let mut declared = read_json(&fixture.repo.join(GENMC));
    let case = get(get(&declared, "cases"), "join-production").clone();
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = object.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    cases.insert(name, case);
    replace_entry(&fixture.repo, GENMC, json::line(&declared).as_bytes());
}

/// A GenMC case name that is no one plain file-name component is refused before the lane starts and
/// before a path is built from it. The name here is of the `join` family, so its kernel file and its
/// failure stand, and it climbs from the directory the lane removes and makes for a case, `run-<case>`
/// beside the kernel package, to a directory under the fixture: the run ends with exit 2 and the copy's
/// check's sentence, starts no lane, builds nothing, and the directory keeps its one file. In the
/// control the same row names a case of a plain name and the lane starts twice, on the unweakened copy
/// and under the plant: the stand-in removes and makes that case's run directory at each call by the
/// name it is given, so the directory holds the second call's file and not the first's.
#[test]
fn a_genmc_case_name_with_path_parts_is_refused_before_the_lane() {
    let climbing = "join/../../../../../../disposable";
    let fixture = Fixture::new("refused-case-name");
    let disposable = fixture.base.join("disposable");
    fs::create_dir(&disposable).expect("made");
    fs::write(disposable.join("kept"), "kept\n").expect("written");
    declared_as(&fixture, climbing);
    fixture.commit_with(|catalog| {
        needing(
            catalog,
            JOIN_ROW,
            vec![entry("genmc", &[climbing], JOIN_FREED)],
        );
    });
    let ran = fixture.run_rows(&[JOIN_ROW]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(
        ran.stderr.contains(
            "check refuses the copy's catalog: unreadable catalog or declaration: the GenMC \
             declaration names the case 'join/../../../../../../disposable', and a case name is a \
             lowercase ASCII letter followed by lowercase ASCII letters, digits, _ or -"
        ),
        "{}",
        ran.stderr
    );
    nothing_ran(&fixture, &ran);
    let listed: Vec<_> = fs::read_dir(&disposable)
        .expect("lists")
        .map(|entry| entry.expect("lists").file_name())
        .collect();
    assert_eq!(listed, ["kept"]);
    assert_eq!(fs::read(disposable.join("kept")).expect("reads"), b"kept\n");
    assert!(
        !fixture
            .resolved("work/evidence")
            .join("001-baseline-genmc")
            .exists(),
        "no evidence directory of the lane"
    );

    let control = Fixture::new("refused-case-name-control");
    control.commit();
    let ran = control.run_rows(&[JOIN_ROW]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    let calls = control.lines(".lane");
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|call| call.ends_with(" genmc pr join-production")),
        "{calls:?}"
    );
    let package = string(get(&read_json(&control.repo.join(GENMC)), "package"));
    let run = control
        .resolved("work/copy")
        .join(package)
        .join("../run-join-production");
    let mut left: Vec<String> = fs::read_dir(&run)
        .expect("the run directory lists")
        .map(|entry| {
            entry
                .expect("lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["Cargo.toml", "call-2"],
        "the second call removed what the first made"
    );
}

/// A copy that is not the tree of the revision the report names is refused before the pins, the catalog
/// or a test is used: `git archive` leaves a file marked `export-ignore` out of the copy, expands a
/// `$Format$` placeholder in one marked `export-subst`, and writes one marked `eol=crlf` with other line
/// ends. Each run ends with exit 2 and names the revision and the first path that differs, writes no
/// report and starts no `cargo` and no lane. The workflow file, which the pins are read from, and the
/// catalog, which the copy's check reads, are each left out in a row of their own, and each run ends
/// with that sentence and not with a pin's or the check's refusal. In the control the attributes file
/// marks no path so, and the run completes.
#[test]
fn a_copy_that_differs_from_the_revisions_tree_is_refused() {
    let rows: [(&str, &[u8], &str); 5] = [
        ("SECURITY.md export-ignore\n", b"", "SECURITY.md"),
        (
            ".github/workflows/agent-checks.yml export-ignore\n",
            b"",
            ".github/workflows/agent-checks.yml",
        ),
        (
            "verification/orderings/expected.json export-ignore\n",
            b"",
            "verification/orderings/expected.json",
        ),
        (
            "planted.txt export-subst\n",
            b"commit $Format:%H$\n",
            "planted.txt",
        ),
        ("planted.txt text eol=crlf\n", b"one\ntwo\n", "planted.txt"),
    ];
    for (index, (attributes, planted, differs)) in rows.into_iter().enumerate() {
        let fixture = Fixture::new(&format!("refused-attributes-{index}"));
        replace_entry(&fixture.repo, ".gitattributes", attributes.as_bytes());
        replace_entry(
            &fixture.repo,
            "verification/orderings/beside.txt",
            b"kept\n",
        );
        if !planted.is_empty() {
            replace_entry(&fixture.repo, "planted.txt", planted);
        }
        let revision = fixture.commit();
        let ran = fixture.run_rows(&[RUN_FENCE]);
        assert_eq!(ran.code(), Some(2), "{attributes}: {}", ran.stderr);
        assert!(
            ran.stderr.contains(&format!(
                "weaken-orderings: the copy is not the tree of {revision}: it differs at '{differs}'"
            )),
            "{attributes}: {}",
            ran.stderr
        );
        nothing_ran(&fixture, &ran);
        assert!(!fixture.resolved("work/progress.json").exists());
        assert!(fixture.repo.join(differs).is_file());
    }
    let control = Fixture::new("refused-attributes-control");
    replace_entry(&control.repo, ".gitattributes", b"planted.txt -text\n");
    replace_entry(&control.repo, "planted.txt", b"commit $Format:%H$\r\n");
    let revision = control.commit();
    let ran = control.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(string(get(ran.report(), "revision")), revision);
    assert_eq!(
        fs::read(control.resolved("work/copy/planted.txt")).expect("reads"),
        b"commit $Format:%H$\r\n"
    );
}

/// A path the revision's tree names as a submodule holds no file of the archive: the copy's comparison
/// holds it to the empty directory `git archive` writes there. A submodule path that an `export-ignore`
/// attribute leaves out of the copy ends the run with exit 2 and its name; in the control the archive
/// keeps the path's directory and the run completes.
#[test]
fn a_submodule_path_the_archive_leaves_out_is_refused() {
    for (attributes, wanted) in [("vendor export-ignore\n", Some(2)), ("", Some(0))] {
        let fixture = Fixture::new("refused-gitlink");
        if !attributes.is_empty() {
            replace_entry(&fixture.repo, ".gitattributes", attributes.as_bytes());
        }
        let planted = fixture.commit();
        git(
            &fixture.repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{planted},vendor"),
            ],
        );
        git(&fixture.repo, &["commit", "-qm", "a submodule path"]);
        let revision = git(&fixture.repo, &["rev-parse", "HEAD"]).trim().to_owned();
        let ran = fixture.run_rows(&[RUN_FENCE]);
        assert_eq!(ran.code(), wanted, "{attributes:?}: {}", ran.stderr);
        if wanted == Some(2) {
            assert!(
                ran.stderr.contains(&format!(
                    "weaken-orderings: the copy is not the tree of {revision}: it differs at 'vendor'"
                )),
                "{}",
                ran.stderr
            );
            nothing_ran(&fixture, &ran);
        } else {
            assert!(fixture.resolved("work/copy/vendor").is_dir());
            assert_eq!(string(get(ran.report(), "revision")), revision);
        }
    }
}

/// The run's Git calls read each object as the repository stores it: with a `refs/replace` entry that
/// puts other bytes in the place of a tracked file's blob, the copy holds the file's own bytes, the
/// comparison with the revision's tree passes and the run completes. A Git call that honors the entry
/// gives the other bytes, which shows the entry stands.
#[test]
fn a_replace_entry_for_a_tracked_blob_changes_no_byte_of_the_copy() {
    let fixture = Fixture::new("replaced-blob");
    replace_entry(&fixture.repo, "planted.txt", b"the tracked bytes\n");
    let revision = fixture.commit();
    let other = fixture.base.join("other.txt");
    fs::write(&other, "the other bytes\n").expect("written");
    let tracked = git(&fixture.repo, &["rev-parse", "HEAD:planted.txt"]);
    let replacement = git(
        &fixture.repo,
        &["hash-object", "-w", other.to_str().expect("UTF-8")],
    );
    git(
        &fixture.repo,
        &["replace", tracked.trim(), replacement.trim()],
    );
    assert_eq!(
        git(&fixture.repo, &["show", "HEAD:planted.txt"]),
        "the other bytes\n",
        "the entry stands for a call that honors it"
    );
    let ran = fixture.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(string(get(ran.report(), "revision")), revision);
    assert_eq!(
        fs::read(fixture.resolved("work/copy/planted.txt")).expect("reads"),
        b"the tracked bytes\n"
    );
}

/// The run's `HEAD` check reads each object as the repository stores it: with a `refs/replace` entry
/// that puts, in the place of the `HEAD` commit, a commit whose launcher differs, the check finds no
/// judged path changed, the copy holds the launcher of the revision, and the run completes and names
/// that revision. A status call that honors the entry names the launcher as changed, which shows the
/// entry would refuse a run that honored it.
#[test]
fn a_replace_entry_for_the_head_commit_changes_no_judged_path() {
    let fixture = Fixture::new("replaced-head");
    let revision = fixture.commit();
    let judged = "scripts/tool.sh";
    let launcher = head_bytes(&fixture.repo, judged);
    replace_entry(
        &fixture.repo,
        judged,
        &[launcher.as_slice(), b"\n"].concat(),
    );
    git(
        &fixture.repo,
        &["commit", "-qa", "--amend", "-m", "another launcher"],
    );
    let other = git(&fixture.repo, &["rev-parse", "HEAD"]);
    git(&fixture.repo, &["reset", "-q", "--hard", &revision]);
    git(&fixture.repo, &["replace", &revision, other.trim()]);
    assert_eq!(
        git(&fixture.repo, &["rev-parse", "HEAD"]).trim(),
        revision,
        "HEAD names the revision"
    );
    assert_eq!(
        git(&fixture.repo, &["status", "--porcelain", "--", judged]),
        format!("M  {judged}\n"),
        "a status that honors the entry names the launcher"
    );
    let ran = fixture.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(string(get(ran.report(), "revision")), revision);
    assert_eq!(
        fs::read(fixture.resolved(&format!("work/copy/{judged}"))).expect("reads"),
        launcher
    );
}

#[test]
fn a_refused_catalog_or_declaration_stops_the_run() {
    let fixture = Fixture::new("refused-catalog");
    fixture.commit_with(|catalog| {
        row(catalog, "grace-visit").insert(
            "replace",
            text("const VISIT: Ordering = Ordering::Relaxed;"),
        );
    });
    let ran = fixture.run_rows(&["grace-visit"]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(
        ran.stderr.contains("check refuses the copy's catalog"),
        "{}",
        ran.stderr
    );
    assert!(!ran.stderr.contains("; stop: "), "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
    let declaration = fixture.repo.join(GENMC);
    let mut declared = read_json(&declaration);
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    object.insert("package", Value::Null);
    replace_entry(&fixture.repo, GENMC, json::line(&declared).as_bytes());
    fixture.commit();
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("package")),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    assert!(
        ran.stderr.contains("check refuses the copy's catalog"),
        "{}",
        ran.stderr
    );
    assert_eq!(ran.stderr.lines().count(), 2, "{}", ran.stderr);
    nothing_ran(&fixture, &ran);
}

/// The refusal precedes the report, every `cargo` call, every test and every lane call of the run.
fn nothing_ran(fixture: &Fixture, ran: &Ran) {
    assert!(ran.report.is_none());
    assert_eq!(fixture.stub_calls(), Vec::<Value>::new());
    assert_eq!(fixture.lines(".log"), Vec::<String>::new());
    assert_eq!(fixture.lines(".lane"), Vec::<String>::new());
}

#[test]
fn a_stray_source_in_the_invoking_checkout_leaves_the_copy_s_check_alone() {
    let fixture = Fixture::new("stray");
    fixture.commit();
    replace_entry(
        &fixture.repo,
        "crates/kestrike/src/stray.rs",
        b"#[path = concat!(\"storage/\", \"fill.rs\")] mod fill;\n",
    );
    let read = |path: &str| read_decoded(&fixture.repo, path);
    let (report, code) = check(
        &read,
        &fixture.repo,
        &fixture.repo,
        EXTERNAL,
        &package_sources,
    );
    assert_eq!(code, 1, "{report:?}");
    let messages: Vec<String> = items(get(&report, "refusals"))
        .iter()
        .map(|entry| string(get(entry, "message")))
        .collect();
    assert!(
        messages.contains(
            &"crates/kestrike/src/stray.rs holds a path attribute the scope rule cannot read"
                .to_owned()
        ),
        "{messages:?}"
    );
    let ran = fixture.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

#[test]
fn a_shaping_cargo_configuration_or_another_loom_stops_the_run() {
    let fixture = Fixture::new("shaping");
    fixture.commit();
    let elsewhere = fixture.base.join("elsewhere").display().to_string();
    let target = format!("{{\"build\": {{\"target-dir\": \"{elsewhere}\"}}}}");
    let build = format!("{{\"build\": {{\"build-dir\": \"{elsewhere}\"}}}}");
    let refusals: [(&str, Vec<Setting>, &str); 9] = [
        (
            RUN_FENCE,
            env(&[(
                "STUB_CONFIG",
                "{\"env\": {\"LOOM_MAX_PREEMPTIONS\": \"1\"}}",
            )]),
            "env.LOOM_MAX_PREEMPTIONS",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_CONFIG", &target)]),
            "build.target-dir",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_CONFIG", &build)]),
            "build.build-dir",
        ),
        (
            JOIN_ROW,
            env(&[("STUB_CONFIG_KERNELS", &target)]),
            "build.target-dir",
        ),
        (
            RUN_FENCE,
            env(&[
                ("STUB_CONFIG_EXIT", "101"),
                ("STUB_CONFIG_ERR", "error: unknown -Z flag"),
            ]),
            "exited 101; its standard error is withheld",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_CONFIG", "[\"build\"]")]),
            "printed a JSON value other than a table",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_CONFIG", "{\"build\": 1}")]),
            "shapes the build: the cargo configuration's build is a value other than a table",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_LOOM", "loom v0.7.3")]),
            "the copy resolves loom v0.7.3",
        ),
        (
            RUN_FENCE,
            env(&[("STUB_TREE_EXIT", "101")]),
            "the copy resolves loom unresolved",
        ),
    ];
    for (index, (id, ambient, wanted)) in refusals.into_iter().enumerate() {
        let ran = fixture.run_with(
            &[id],
            Opts {
                work: Some(fixture.work(&format!("config-{index}"))),
                env: ambient,
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{wanted}: {}", ran.stderr);
        assert!(ran.stderr.contains(wanted), "{wanted}: {}", ran.stderr);
        assert!(ran.report.is_none());
        assert_eq!(fixture.lines(".log"), Vec::<String>::new());
        assert_eq!(fixture.lines(".lane"), Vec::<String>::new());
    }
    let ran = fixture.run_with(
        &[JOIN_ROW],
        Opts {
            work: Some(fixture.work("genmc-only")),
            env: env(&[
                ("STUB_LOOM", "loom v0.7.3"),
                ("STUB_CONFIG", "{\"env\": {\"LOOM_X\": \"1\"}}"),
            ]),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(
        string(get(get(ran.report(), "pins"), "loom resolved")),
        "v0.7.3"
    );
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("loom-only")),
            env: env(&[(
                "STUB_CONFIG_KERNELS",
                "{\"build\": {\"target-dir\": \"/x\"}}",
            )]),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    for call in fixture.stub_calls() {
        assert!(!string(get(&call, "cwd")).ends_with("kernels"), "{call:?}");
    }
}

fn binding<'d>(declared: &'d mut Value, id: &str) -> &'d mut kestrike_tools::json::Object {
    let Value::Object(declared) = declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Array(bindings)) = declared.get_mut("bindings") else {
        panic!("the declaration lists bindings");
    };
    bindings
        .iter_mut()
        .find_map(|entry| match entry {
            Value::Object(entry) if entry.get("id") == Some(&text(id)) => Some(entry),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no binding {id}"))
}

fn case<'d>(declared: &'d mut Value, name: &str) -> &'d mut kestrike_tools::json::Object {
    let Value::Object(declared) = declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = declared.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    match cases.get_mut(name) {
        Some(Value::Object(case)) => case,
        _ => panic!("no case {name}"),
    }
}

#[test]
fn a_genmc_declaration_the_copys_judge_refuses_stops_a_run_that_selects_a_case() {
    let fixture = Fixture::new("declaration");
    let declaration = fixture.repo.join(GENMC);
    let committed = read_json(&declaration);
    type Change = fn(&mut Value);
    let changes: [(&str, Change, &str); 2] = [
        (
            "drifted",
            |declared| {
                binding(declared, "claim-load").insert("orderings", texts(&["Acquire"]));
            },
            "correspondence drift: claim-load",
        ),
        (
            "disagreeing",
            |declared| {
                case(declared, "credit-seq-empty").insert("litmus", texts(&["L0-no-fences"]));
            },
            "credit-seq-empty is declared positive",
        ),
    ];
    for (name, change, wanted) in changes {
        let mut planted = committed.clone();
        change(&mut planted);
        replace_entry(&fixture.repo, GENMC, json::line(&planted).as_bytes());
        fixture.commit();
        let ran = fixture.run_with(
            &[CREDIT_ROW],
            Opts {
                work: Some(fixture.work(name)),
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{name}: {}", ran.stderr);
        assert!(ran.stderr.contains(wanted), "{name}: {}", ran.stderr);
        assert_eq!(ran.stderr.lines().count(), 2, "{}", ran.stderr);
        assert!(ran.report.is_none());
        assert_eq!(fixture.lines(".lane"), Vec::<String>::new());
    }
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("loom-only")),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(results(ran.report(), RUN_FENCE), ["survived"; 2]);
}

#[test]
fn a_planted_file_a_text_restore_cannot_reproduce_is_refused() {
    let fixture = Fixture::new("line-endings");
    let files = super::standins::scoped_files(&fixture.repo);
    let bytes = String::from_utf8(head_bytes(&fixture.repo, &files[0]))
        .expect("UTF-8")
        .replace('\n', "\r\n");
    replace_entry(&fixture.repo, &files[0], bytes.as_bytes());
    fixture.commit();
    let ran = fixture.run_rows(&[CREDIT_ROW]);
    assert_eq!(ran.code(), Some(2), "{}", ran.stderr);
    let wanted = format!("the scoped files ['{}'] hold line endings", files[0]);
    assert!(ran.stderr.contains(&wanted), "{}", ran.stderr);
    assert!(ran.report.is_none());
    assert_eq!(fixture.lines(".lane"), Vec::<String>::new());
}

/// A work directory inside the checkout is refused when the checkout is named through a link, as the
/// tool compares the two resolved paths.
#[test]
fn a_work_directory_inside_a_checkout_named_through_a_link_is_refused() {
    let fixture = Fixture::new("refused-linked-top");
    fixture.commit();
    let alias = fixture.base.join("alias");
    symlink(&fixture.repo, &alias).expect("linked");
    let output = std::process::Command::new(super::BINARY)
        .arg(&alias)
        .args(["weaken-orderings", "run", "--work"])
        .arg(fixture.repo.join("work"))
        .current_dir(&fixture.base)
        .output()
        .expect("the binary starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "weaken-orderings: the work directory {} lies inside the checkout {}\n",
            fixture.repo.join("work").display(),
            fixture.repo.display()
        ),
        "the refusal names the resolved checkout it compared"
    );
    assert!(!fixture.repo.join("work").exists());
}

/// A `tar` that exits 1 without reading the archive ends the copy: `git archive` gets a broken pipe, and
/// the run exits 1 with the pipeline's failure and starts no stand-in.
#[test]
fn a_tar_that_ends_early_fails_the_copy() {
    let fixture = Fixture::new("refused-tar");
    fixture.commit();
    executable(&fixture.base.join("bin/tar"), "#!/bin/sh\nexit 1\n");
    let work = fixture.work("work");
    let mut running = fixture.start(&[RUN_FENCE], &work, Value::Object(json::Object::new()));
    let status = running.wait(std::time::Duration::from_secs(60));
    assert_eq!(status.code(), Some(1), "{:?}", fixture.lines(".stderr"));
    assert!(
        fixture
            .halt_line()
            .contains("Command 'git archive | tar -x' returned non-zero exit status"),
        "{:?}",
        fixture.lines(".stderr")
    );
    assert!(!work.join("report.json").exists());
    assert_eq!(fixture.stub_calls(), Vec::<Value>::new());
    assert_eq!(fixture.lines(".log"), Vec::<String>::new());
    assert_eq!(fixture.lines(".lane"), Vec::<String>::new());
}

/// A completed run whose standard output refuses its result line exits 120 and leaves its report
/// written.
#[test]
fn a_run_whose_standard_output_refuses_its_line_exits_120_with_its_report() {
    let fixture = Fixture::new("refused-stdout");
    fixture.commit();
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            full_stdout: true,
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(120), "{}", ran.stderr);
    assert_eq!(results(ran.report(), RUN_FENCE), ["survived"; 2]);
}

/// The size of a page, which is the size of one slot of a pipe.
fn page() -> usize {
    // SAFETY: `sysconf` takes one integer and reads no memory of the caller.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page size")
}

/// A pipe for the run's standard output with every slot used and `free` bytes of room in its last
/// slot, at whatever capacity the kernel gives a request for two pages, with the writer's file status
/// flags set nonblocking where `nonblocking`. A write of `free` bytes or fewer lands in the last slot,
/// and a longer write of at most a page finds no room: the fill ends by asking a nonblocking write of
/// `free` bytes and one more, which the pipe refuses whole. Returns the read end, the write end and
/// the bytes the pipe holds.
fn used_pipe(
    free: usize,
    nonblocking: bool,
) -> (std::io::PipeReader, std::io::PipeWriter, Vec<u8>) {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    let fd = writer.as_raw_fd();
    let page = page();
    assert!(free < page, "the last slot holds some filler");
    let wanted = libc::c_int::try_from(2 * page).expect("two pages fit an int");
    // SAFETY: `fd` is the open write end the test holds; `F_SETPIPE_SZ` takes an integer size,
    // `F_GETPIPE_SZ` and `F_GETFL` no argument and `F_SETFL` an integer flag mask.
    let capacity = unsafe {
        libc::fcntl(fd, libc::F_SETPIPE_SZ, wanted);
        let flags = libc::fcntl(fd, libc::F_GETFL);
        assert_eq!(libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK), 0);
        libc::fcntl(fd, libc::F_GETPIPE_SZ)
    };
    let capacity = usize::try_from(capacity).expect("the pipe's capacity reads");
    let slots = capacity / page;
    assert!(slots >= 1 && slots * page == capacity, "{capacity}");
    let mut held = Vec::new();
    for slot in 0..slots {
        let chunk = vec![b'.'; if slot + 1 == slots { page - free } else { page }];
        assert_eq!(
            writer.write(&chunk).expect("a slot takes its filler"),
            chunk.len()
        );
        held.extend_from_slice(&chunk);
    }
    let refused = writer
        .write(&vec![b'.'; free + 1])
        .expect_err("no room for one byte more");
    assert_eq!(refused.kind(), std::io::ErrorKind::WouldBlock);
    if !nonblocking {
        // SAFETY: as above.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            assert_eq!(libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK), 0);
        }
    }
    (reader, writer, held)
}

/// The result line reaches standard output through one write of the standard library's locked
/// stream, which writes a line shorter than its buffer of 1,024 bytes, as each line here is, in one
/// call. A pipe whose slots are all used and whose last slot has room takes the line behind the
/// bytes it held, and the run exits with its code. A descriptor 1 open for reading alone discards the
/// line, and the run exits with its code. A full pipe set nonblocking refuses the line, and the run
/// exits 120. A nonblocking pipe with room for every byte of the line but its last refuses the line
/// whole: the run exits 120 and the pipe holds its filler alone, where a line written in two parts
/// would leave its text there; with room for the whole line the same pipe takes it, and the run exits
/// with its code. In the control standard output is `/dev/null`. Each run's report is written.
#[test]
fn the_result_line_is_one_write_of_the_locked_standard_output() {
    use std::io::Read;
    let fixture = Fixture::new("result-line");
    fixture.commit();
    let run = |name: &str, stdout: std::process::Stdio| {
        let mut running = fixture.start_into(&[RUN_FENCE], &fixture.work(name), plan(&[]), stdout);
        let status = running.wait(std::time::Duration::from_secs(120));
        let report = fixture.resolved(name).join("report.json");
        assert_eq!(
            results(&read_json(&report), RUN_FENCE),
            ["survived"; 2],
            "{name}"
        );
        status.code()
    };
    // The line's opening as the tool writes it: the report's path as a JSON string.
    let opening = |name: &str| {
        let report = fixture.resolved(name).join("report.json");
        let report = json::Text::from(report.to_str().expect("UTF-8"));
        format!("{{\"report\": {}, ", json::line(&Value::String(report)))
    };
    let taken = |mut reader: std::io::PipeReader, held: &[u8]| {
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).expect("reads");
        let (filler, line) = taken.split_at(held.len());
        assert_eq!(filler, held);
        String::from_utf8(line.to_vec()).expect("UTF-8")
    };
    let code = run("control", std::process::Stdio::null());
    assert!(matches!(code, Some(0 | 1)), "{code:?}");
    let (reader, writer, held) = used_pipe(page() - 100, false);
    assert_eq!(
        run("last-slot", writer.into()),
        code,
        "{}",
        fixture.halt_line()
    );
    let line = taken(reader, &held);
    let members = line
        .strip_prefix(&opening("last-slot"))
        .unwrap_or_else(|| panic!("{line:?}"));
    assert!(members.ends_with("}\n"), "{line:?}");
    assert_eq!(line.matches('\n').count(), 1, "{line:?}");
    let readable = fs::File::open("/dev/null").expect("opens");
    assert_eq!(
        run("read-only", readable.into()),
        code,
        "{}",
        fixture.halt_line()
    );
    let (reader, writer, held) = used_pipe(0, true);
    assert_eq!(
        run("nonblocking", writer.into()),
        Some(120),
        "{}",
        fixture.halt_line()
    );
    assert_eq!(taken(reader, &held), "");
    for (name, short, wanted) in [("one-short", 1, Some(120)), ("fits", 0, code)] {
        let line = format!("{}{members}", opening(name));
        let (reader, writer, held) = used_pipe(line.len() - short, true);
        assert_eq!(
            run(name, writer.into()),
            wanted,
            "{name}: {}",
            fixture.halt_line()
        );
        let wanted = if short == 0 { line.as_str() } else { "" };
        assert_eq!(taken(reader, &held), wanted, "{name}");
    }
}

#[test]
fn a_copy_whose_scoped_file_or_model_source_holds_a_lone_carriage_return_stops_the_run() {
    let fixture = Fixture::new("run-lone-return");
    let scoped = super::standins::scoped_files(&fixture.repo)[0].clone();
    let (model, _) = run_site();
    for (name, file) in [("scoped", scoped), ("model", model)] {
        let committed = String::from_utf8(head_bytes(&fixture.repo, &file)).expect("UTF-8");
        replace_entry(&fixture.repo, &file, format!("{committed}\r").as_bytes());
        fixture.commit();
        let ran = fixture.run_with(
            &[RUN_FENCE],
            Opts {
                work: Some(fixture.work(name)),
                ..Opts::default()
            },
        );
        assert_eq!(ran.code(), Some(2), "{name}: {}", ran.stderr);
        let line = committed.matches('\n').count() + 1;
        let wanted = format!(
            "{{'refusal': 'scope file', 'message': '{file}:{line}: a carriage return with no line \
             feed behind it'}}"
        );
        assert!(
            ran.stderr.contains("check refuses the copy's catalog: ["),
            "{name}: {}",
            ran.stderr
        );
        assert!(ran.stderr.contains(&wanted), "{name}: {}", ran.stderr);
        let stop = format!(
            "]; stop: '{file}:{line}: a source that holds a carriage return with no line feed behind \
             it; no file is excluded, and each file the declarations would exclude counts as \
             production'\n"
        );
        assert!(ran.stderr.ends_with(&stop), "{name}: {}", ran.stderr);
        nothing_ran(&fixture, &ran);
        replace_entry(&fixture.repo, &file, committed.as_bytes());
        fixture.commit();
    }
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(fixture.work("restored")),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
}

/// A `git` or a `tar` first on `PATH` without an interpreter line fails its start with the kernel's
/// `ENOEXEC` (os error 8), and its text never runs: the run exits 1 with no report. The same text
/// behind an interpreter line writes its marker and hands over to the host's program, and the run
/// reports.
#[test]
fn a_git_or_a_tar_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    use crate::scratch_support::{MARK, delegating, executable_on};
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    for (program, delegate) in [("git", "REAL_GIT"), ("tar", "REAL_TAR")] {
        let real = executable_on(program, &path);
        for interpreter in [false, true] {
            let fixture = Fixture::new("refused-start");
            fixture.commit();
            executable(
                &fixture.base.join("bin").join(program),
                &delegating(interpreter, MARK, delegate),
            );
            let real = real.to_str().expect("a UTF-8 path").to_owned();
            let ran = fixture.run_with(
                &[RUN_FENCE],
                Opts {
                    env: vec![(delegate, Some(real))],
                    ..Opts::default()
                },
            );
            let marker = fixture.base.join("bin/ran").exists();
            let arm = format!("{program}, interpreter line {interpreter}: {}", ran.stderr);
            assert_eq!(marker, interpreter, "{arm}");
            if interpreter {
                assert_eq!(ran.code(), Some(0), "{arm}");
                assert!(ran.report.is_some(), "{arm}");
            } else {
                assert_eq!(ran.code(), Some(1), "{arm}");
                assert_eq!(
                    ran.stderr.lines().last(),
                    Some("weaken-orderings: Exec format error (os error 8)"),
                    "{arm}"
                );
                assert!(ran.report.is_none(), "{arm}");
            }
        }
    }
}
