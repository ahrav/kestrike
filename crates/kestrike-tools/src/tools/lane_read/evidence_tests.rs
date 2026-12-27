use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{Kind, Reader, Refusal, bounded, physical, read, within};
use crate::environ::Environ;
use crate::paths::tests::Scratch;

const LEAD: &str = "a lane writes and removes its records under EVIDENCE";
const WHOSE: &str = "whose records a lane writes and removes";
const LIMIT: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_secs(10);

fn made(path: &Path) -> PathBuf {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path.to_path_buf()
}

fn environ(bin: &Path) -> Environ {
    let path = format!("{}:/usr/bin:/bin", bin.display());
    vec![
        ("PATH".into(), path.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
    ]
}

fn judged(bin: &Path, evidence: &Path, limit: Duration) -> (Option<String>, String) {
    let environ = environ(bin);
    let mut reader = Reader {
        environ: &environ,
        top: Path::new("/"),
        limit,
        grace: GRACE,
        start: read,
        said: Vec::new(),
    };
    let refusal = reader.judged(Kind::Lane, evidence, None, &[]);
    let said = String::from_utf8_lossy(&reader.said).into_owned();
    let sentence = refusal.map(|Refusal { sentence, recorded }| {
        assert!(!recorded, "{sentence}");
        sentence
    });
    (sentence, said)
}

fn repository(top: &Path, bare: bool) {
    let mut init = Command::new("git");
    init.args(["init", "--quiet", "--template="]);
    if bare {
        init.arg("--bare");
    }
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            init.env_remove(name);
        }
    }
    init.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let made = init.arg(top).output().expect("git starts");
    assert!(made.status.success(), "{made:?}");
}

fn stand_in(bin: &Path, body: &str) {
    let git = made(bin).join("git");
    crate::stand_in::executable_private(&git, &format!("#!/bin/sh\n{body}\n"));
}

#[test]
fn a_directory_outside_every_repository_passes_with_its_last_steps_missing() {
    let scratch = Scratch::new("evidence-plain");
    let bin = made(&scratch.0.join("bin"));
    let held = made(&scratch.0.join("held"));
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    let absent = held.join("not/made");
    assert_eq!(judged(&bin, &absent, LIMIT), (None, String::new()));
    assert_eq!(physical(&absent), Some(absent.clone()));
    assert!(!absent.exists() && !held.join("not").exists());
}

#[test]
fn a_lane_s_evidence_at_or_under_a_git_directory_is_refused() {
    let scratch = Scratch::new("evidence-git");
    let bin = made(&scratch.0.join("bin"));
    let tree = scratch.0.join("tree");
    repository(&tree, false);
    let heads = tree.join(".git/refs/heads");
    let (refusal, _) = judged(&bin, &heads, LIMIT);
    let named = format!(
        "{LEAD}, and {} stands in a directory named .git",
        heads.display()
    );
    assert_eq!(refusal, Some(named));
    let bare = scratch.0.join("bare");
    repository(&bare, true);
    for under in ["", "refs/heads", "refs/heads/not/made"] {
        let held = bare.join(under);
        let (refusal, _) = judged(&bin, &held, LIMIT);
        let shaped = format!(
            "{LEAD}, and {} stands in the Git directory {}",
            held.display(),
            bare.display()
        );
        assert_eq!(refusal, Some(shaped), "{under}");
    }
    assert_eq!(judged(&bin, &tree.join("evidence"), LIMIT).0, None);
}

#[test]
fn a_lane_s_evidence_under_the_directory_git_names_at_a_work_tree_is_refused() {
    let scratch = Scratch::new("evidence-named");
    let bin = scratch.0.join("bin");
    let tree = made(&scratch.0.join("tree"));
    let entry = |named: &Path| {
        fs::write(tree.join(".git"), format!("gitdir: {}\n", named.display()))
            .expect("the entry is written");
    };
    let store = made(&tree.join("store"));
    let held = store.join("held");
    let other = made(&scratch.0.join("other"));
    let answer = |git_dir: &Path, common: &Path| {
        format!(
            "case \" $* \" in *' --git-dir '*) echo '{}' ;; *' ls-files '*) ;; *) echo '{}' ;; esac",
            git_dir.display(),
            common.display()
        )
    };
    for (git_dir, common, name) in [
        (&store, &other, "Git directory"),
        (&other, &store, "common directory"),
    ] {
        stand_in(&bin, &answer(git_dir, common));
        entry(git_dir);
        let sentence = format!(
            "{LEAD}, and {} stands in the {name} {}",
            held.display(),
            store.display()
        );
        assert_eq!(judged(&bin, &held, LIMIT).0, Some(sentence), "{name}");
    }
    stand_in(&bin, &answer(&other, &other));
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    let another = format!(
        "{LEAD}, and at {at} git rev-parse --git-dir names {}, neither the entry .git there nor \
         the directory that entry's gitdir line names, so Git lists the tracked entries of \
         another repository than the one at {at}",
        other.display(),
        at = tree.display()
    );
    for named in ["gitdir: elsewhere\n", "gitdir: \n", "elsewhere\n", ""] {
        fs::write(tree.join(".git"), named).expect("the entry is written");
        let refusal = judged(&bin, &held, LIMIT).0;
        assert_eq!(refusal.as_ref(), Some(&another), "{named:?}");
    }
    entry(Path::new("../other"));
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    entry(&other);
    let unnamed = |word: &str| {
        format!(
            "git rev-parse {word} could not name a directory at {} for {}, {WHOSE}",
            tree.display(),
            held.display()
        )
    };
    for (body, word) in [
        ("echo 'fatal: no repository' >&2; exit 128", "--git-dir"),
        ("echo relative", "--git-dir"),
        ("exit 0", "--git-dir"),
        (
            &*format!(
                "case \" $* \" in *' --git-dir '*) echo '{}' ;; *) echo /absent/x ;; esac",
                other.display()
            ),
            "--git-common-dir",
        ),
    ] {
        stand_in(&bin, body);
        assert_eq!(judged(&bin, &held, LIMIT).0, Some(unnamed(word)), "{body}");
    }
    stand_in(&bin, "exec sleep 30");
    let (refusal, said) = judged(&bin, &held, Duration::from_millis(200));
    assert_eq!(refusal, Some(unnamed("--git-dir")));
    assert_eq!(said, "lane-read: git did not end within 0.2 seconds\n");
}

fn named(kind: Kind, evidence: &Path, names: &[&str]) -> Option<String> {
    let environ = environ(Path::new("/nonexistent"));
    let mut reader = Reader {
        environ: &environ,
        top: Path::new("/"),
        limit: LIMIT,
        grace: GRACE,
        start: read,
        said: Vec::new(),
    };
    let refusal = reader.judged(kind, evidence, None, names);
    refusal.map(|refusal| refusal.sentence)
}

#[test]
fn a_lane_s_evidence_that_holds_a_parent_step_is_refused_and_a_link_to_a_plain_directory_passes() {
    let scratch = Scratch::new("evidence-link");
    let held = made(&scratch.0.join("held"));
    let linked = scratch.0.join("linked");
    symlink(&held, &linked).expect("the link is made");
    assert_eq!(named(Kind::Lane, &linked, &[]), None);
    assert_eq!(named(Kind::Lane, &linked.join("below"), &[]), None);
    let stepped = scratch.0.join("held/../held");
    let sentence = format!("{LEAD}, and {} holds a .. step", stepped.display());
    assert_eq!(named(Kind::Lane, &stepped, &[]), Some(sentence));
}

#[test]
fn a_git_directory_reached_through_a_link_on_the_path_is_refused() {
    let scratch = Scratch::new("evidence-alias");
    let tree = scratch.0.join("tree");
    repository(&tree, false);
    let alias = scratch.0.join("alias");
    symlink(tree.join(".git"), &alias).expect("the link is made");
    let held = alias.join("refs/heads");
    let sentence = format!(
        "{LEAD}, and {} stands in a directory named .git",
        held.display()
    );
    assert_eq!(named(Kind::Lane, &held, &[]), Some(sentence));
}

#[test]
fn a_named_entry_that_is_a_link_or_holds_a_git_directory_is_refused() {
    let scratch = Scratch::new("evidence-named-entry");
    let held = made(&scratch.0.join("held"));
    let outside = scratch.0.join("outside.md");
    fs::write(&outside, "kept\n").expect("the file is written");
    made(&held.join("tlc/states"));
    assert_eq!(named(Kind::Lane, &held, &["summary.md", "tlc"]), None);
    symlink(&outside, held.join("summary.md")).expect("the link is made");
    let sentence = format!(
        "{LEAD}, and {}/summary.md is a symbolic link",
        held.display()
    );
    assert_eq!(
        named(Kind::Lane, &held, &["summary.md", "tlc"]),
        Some(sentence)
    );
    assert_eq!(named(Kind::Lane, &held, &["tlc"]), None);
    let planted = held.join("tlc/states/planted");
    repository(&planted, true);
    let sentence = format!(
        "{LEAD}, and {}/tlc holds the Git directory {}",
        held.display(),
        planted.display()
    );
    assert_eq!(named(Kind::Lane, &held, &["tlc"]), Some(sentence));
    let run = made(&scratch.0.join("run"));
    repository(&run.join("quint/planted"), true);
    let sentence = format!(
        "a Quint run removes the earlier records under EVIDENCE, and {}/quint holds the Git \
         directory {}",
        run.display(),
        run.join("quint/planted").display()
    );
    assert_eq!(named(Kind::Run, &run, &[]), Some(sentence));
}

#[test]
fn a_join_s_shards_entry_that_is_a_link_or_holds_no_directory_is_refused() {
    let scratch = Scratch::new("evidence-shards");
    let held = made(&scratch.0.join("held"));
    let lead = format!(
        "the Quint join reads each shard's evidence under {}/shards",
        held.display()
    );
    assert_eq!(named(Kind::Join, &held, &[]), None);
    let elsewhere = made(&scratch.0.join("elsewhere/quint-shard-0-1-1"));
    let shards = held.join("shards");
    symlink(elsewhere.parent().expect("a parent"), &shards).expect("the link is made");
    let sentence = format!("{lead}, and {} is a symbolic link", shards.display());
    assert_eq!(named(Kind::Join, &held, &[]), Some(sentence));
    fs::remove_file(&shards).expect("the link is removed");
    made(&shards);
    fs::write(shards.join("note.txt"), "").expect("the file is written");
    let sentence = format!("{lead}, and {} holds no directory", shards.display());
    assert_eq!(named(Kind::Join, &held, &[]), Some(sentence));
    made(&shards.join("quint-shard-0-1-1"));
    assert_eq!(named(Kind::Join, &held, &[]), None);
}

fn judged_as(kind: Kind, evidence: &Path, names: &[&str]) -> Option<Refusal> {
    let environ = environ(Path::new("/nonexistent"));
    let mut reader = Reader {
        environ: &environ,
        top: Path::new("/"),
        limit: LIMIT,
        grace: GRACE,
        start: read,
        said: Vec::new(),
    };
    reader.judged(kind, evidence, None, names)
}

#[test]
fn a_work_tree_whose_git_entry_is_a_file_under_a_named_tree_is_refused() {
    let scratch = Scratch::new("evidence-gitfile");
    let held = made(&scratch.0.join("held"));
    let work = made(&held.join("tlc/work"));
    fs::write(work.join(".git"), "gitdir: /elsewhere\n").expect("the entry is written");
    let sentence = format!(
        "{LEAD}, and {}/tlc holds a Git work tree at {}",
        held.display(),
        work.display()
    );
    assert_eq!(named(Kind::Lane, &held, &["tlc"]), Some(sentence));
}

#[test]
fn a_named_entry_that_is_a_fifo_or_has_a_second_link_is_refused() {
    let scratch = Scratch::new("evidence-special");
    let held = made(&scratch.0.join("held"));
    let summary = held.join("summary.md");
    let sentence = format!(
        "{LEAD}, and {} is no directory and no regular file with one link",
        summary.display()
    );
    fs::write(&summary, "- a line\n").expect("the summary is written");
    assert_eq!(named(Kind::Lane, &held, &["summary.md"]), None);
    fs::hard_link(&summary, scratch.0.join("second")).expect("the second link is made");
    assert_eq!(
        named(Kind::Lane, &held, &["summary.md"]),
        Some(sentence.clone())
    );
    fs::remove_file(&summary).expect("the summary is removed");
    let made = Command::new("mkfifo")
        .arg(&summary)
        .status()
        .expect("mkfifo starts");
    assert!(made.success(), "{made}");
    assert_eq!(named(Kind::Lane, &held, &["summary.md"]), Some(sentence));
}

#[test]
fn a_run_at_shards_judges_its_named_summary_ahead_of_the_recorded_refusal() {
    let scratch = Scratch::new("evidence-shards-summary");
    let held = made(&scratch.0.join("held"));
    made(&held.join("shards"));
    let recorded = judged_as(Kind::Run, &held, &["summary.md"]).expect("a refusal");
    assert!(recorded.recorded, "{}", recorded.sentence);
    symlink(scratch.0.join("outside.md"), held.join("summary.md")).expect("the link is made");
    let refusal = judged_as(Kind::Run, &held, &["summary.md"]).expect("a refusal");
    let sentence = format!(
        "a Quint run removes the earlier records under EVIDENCE, and {}/summary.md is a symbolic \
         link",
        held.display()
    );
    assert_eq!((refusal.recorded, refusal.sentence), (false, sentence));
}

#[test]
fn a_join_ends_at_a_record_that_a_single_run_alone_writes() {
    for name in ["results.json", "quint.exit", "quint.argv", "quint"] {
        let scratch = Scratch::new("evidence-single-run");
        let held = made(&scratch.0.join("held"));
        made(&held.join("shards/one"));
        assert_eq!(named(Kind::Join, &held, &[]), None, "{name}");
        fs::write(held.join(name), "a single run's\n").expect("the record is written");
        let sentence = format!(
            "the Quint join reads each shard's evidence under {held}/shards, and {held}/{name} is \
             a record of a single run",
            held = held.display()
        );
        assert_eq!(named(Kind::Join, &held, &[]), Some(sentence), "{name}");
    }
}

#[test]
fn a_directory_whose_marks_cannot_be_looked_up_under_a_named_tree_is_refused() {
    let scratch = Scratch::new("evidence-unsearched");
    let held = made(&scratch.0.join("held"));
    let locked = made(&held.join("tlc/locked"));
    for mark in ["HEAD", "commondir"] {
        fs::write(locked.join(mark), "").expect("the mark is written");
    }
    fs::set_permissions(&locked, Permissions::from_mode(0o400)).expect("the mode is set");
    let refusal = named(Kind::Lane, &held, &["tlc"]);
    fs::set_permissions(&locked, Permissions::from_mode(0o700)).expect("the mode is restored");
    let sentence = format!("{}/tlc could not be searched, {WHOSE}", held.display());
    assert_eq!(refusal, Some(sentence));
}

#[test]
fn a_lane_s_evidence_that_holds_a_tracked_file_is_refused_and_an_untracked_one_passes() {
    let scratch = Scratch::new("evidence-tracked");
    let bin = made(&scratch.0.join("bin"));
    let tree = scratch.0.join("tree");
    repository(&tree, false);
    let held = made(&tree.join("evidence"));
    fs::write(held.join("report.json"), "{}\n").expect("the record is written");
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    let added = Command::new("git")
        .arg("-C")
        .arg(&tree)
        .args(["add", "evidence/report.json"])
        .env_remove("GIT_DIR")
        .status()
        .expect("git starts");
    assert!(added.success(), "{added}");
    let sentence = format!(
        "{LEAD}, and Git tracks evidence/report.json under {}",
        held.display()
    );
    assert_eq!(judged(&bin, &held, LIMIT).0, Some(sentence));
    assert_eq!(judged(&bin, &tree.join("other"), LIMIT).0, None);
}

fn git(top: &Path, words: &[&str]) {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            git.env_remove(name);
        }
    }
    let identity = ["-c", "user.name=a", "-c", "user.email=a@b.invalid"];
    let local = [
        "-c",
        "protocol.file.allow=always",
        "-c",
        "commit.gpgsign=false",
    ];
    let ran = git
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("-C")
        .arg(top)
        .args(identity)
        .args(local)
        .args(words)
        .output()
        .expect("git starts");
    assert!(ran.status.success(), "git {words:?}: {ran:?}");
}

#[test]
fn a_lane_s_evidence_in_a_repository_with_a_damaged_head_is_refused_inside_another_work_tree_too() {
    let scratch = Scratch::new("evidence-damaged");
    let bin = made(&scratch.0.join("bin"));
    let outer = scratch.0.join("outer");
    repository(&outer, false);
    git(
        &outer,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    let inner = outer.join("inner");
    repository(&inner, false);
    let held = made(&inner.join("held"));
    fs::write(held.join("report.json"), "{}\n").expect("the record is written");
    git(&inner, &["add", "held/report.json"]);
    let tracked = format!(
        "{LEAD}, and Git tracks held/report.json under {}",
        held.display()
    );
    assert_eq!(judged(&bin, &held, LIMIT).0, Some(tracked));
    fs::write(inner.join(".git/HEAD"), "damaged\n").expect("HEAD is overwritten");
    let another = format!(
        "{LEAD}, and at {at} git rev-parse --git-dir names {}, neither the entry .git there nor \
         the directory that entry's gitdir line names, so Git lists the tracked entries of \
         another repository than the one at {at}",
        outer.join(".git").display(),
        at = inner.display()
    );
    assert_eq!(judged(&bin, &held, LIMIT).0, Some(another));

    let alone = scratch.0.join("alone");
    repository(&alone, false);
    let kept = made(&alone.join("held"));
    fs::write(alone.join(".git/HEAD"), "damaged\n").expect("HEAD is overwritten");
    let unnamed = format!(
        "git rev-parse --git-dir could not name a directory at {} for {}, {WHOSE}",
        alone.display(),
        kept.display()
    );
    assert_eq!(judged(&bin, &kept, LIMIT).0, Some(unnamed));

    let linked = scratch.0.join("linked");
    let place = linked.to_str().expect("the scratch path is UTF-8");
    git(&outer, &["worktree", "add", "--quiet", "--detach", place]);
    assert!(linked.join(".git").is_file(), "premise: a linked work tree");
    assert_eq!(
        judged(&bin, &linked.join("held"), LIMIT),
        (None, String::new())
    );

    let from = outer.to_str().expect("the scratch path is UTF-8");
    let above = scratch.0.join("above");
    repository(&above, false);
    git(&above, &["submodule", "--quiet", "add", from, "sub"]);
    let file = fs::read_to_string(above.join("sub/.git")).expect("premise: a submodule's file");
    assert_eq!(file, "gitdir: ../.git/modules/sub\n");
    assert_eq!(
        judged(&bin, &above.join("sub/held"), LIMIT),
        (None, String::new())
    );
}

#[test]
fn a_git_directory_that_may_be_searched_and_not_read_names_its_own_repository() {
    let scratch = Scratch::new("evidence-searched");
    let bin = made(&scratch.0.join("bin"));
    let tree = scratch.0.join("tree");
    repository(&tree, false);
    let held = made(&tree.join("held"));
    let entry = tree.join(".git");
    let mode = |mode: u32| {
        fs::set_permissions(&entry, Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o300);
    let listed = fs::read_dir(&entry).map(drop);
    let judged = judged(&bin, &held, LIMIT);
    mode(0o700);
    // SAFETY: `geteuid` has no precondition.
    let root = unsafe { libc::geteuid() } == 0;
    assert!(root || listed.is_err(), "premise: {listed:?}");
    assert_eq!(judged, (None, String::new()));
}

fn opening(thread: libc::pid_t) -> bool {
    fs::read_to_string(format!("/proc/self/task/{thread}/syscall")).is_ok_and(|call| {
        call.split_whitespace()
            .next()
            .and_then(|number| number.parse::<libc::c_long>().ok())
            .is_some_and(|number| number == libc::SYS_openat)
    })
}

#[test]
fn a_git_entry_that_is_a_fifo_gets_no_reader_from_the_check_of_its_name() {
    let scratch = Scratch::new("evidence-fifo");
    let above = made(&scratch.0.join("above"));
    let fifo = above.join(".git");
    let made = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo starts");
    assert!(made.success(), "{made}");
    let (named, name) = mpsc::channel();
    let path = fifo.clone();
    let writer = thread::spawn(move || {
        // SAFETY: `gettid` has no precondition.
        let _ = named.send(unsafe { libc::gettid() });
        File::options().write(true).open(path).map(drop)
    });
    let id = name.recv().expect("the writer names its thread");
    let begun = Instant::now();
    while !opening(id) {
        assert!(begun.elapsed() < LIMIT, "the writer reaches its open");
        thread::sleep(Duration::from_millis(1));
    }
    let named = super::names(&above, &above);
    let waits = opening(id) && !writer.is_finished();
    let reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .expect("the FIFO opens for the writer's release");
    writer
        .join()
        .expect("the writer ends")
        .expect("the writer's open returns once a reader stands");
    drop(reader);
    assert!(!named, "a FIFO names no Git directory");
    assert!(waits, "the check opened the FIFO for reading");
}

#[test]
fn a_read_that_gives_no_answer_ends_at_its_wait_and_one_that_answers_is_returned() {
    let began = Instant::now();
    let unanswered = bounded(Duration::from_millis(200), || {
        std::thread::sleep(Duration::from_secs(30));
        7
    })
    .expect("the thread starts");
    assert_eq!(unanswered, None);
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        bounded(Duration::from_secs(10), || 7).expect("the thread starts"),
        Some(7)
    );
}

fn late(_: &Environ, _: &[OsString], _: Duration) -> Result<Output, String> {
    std::thread::sleep(Duration::from_secs(5));
    Err("the start answered".to_owned())
}

#[test]
fn a_start_that_waits_spends_the_read_s_limit_and_one_with_no_answer_ends_at_the_cleanup_timeout() {
    let began = Instant::now();
    let ended = within(Duration::from_secs(4), || {
        std::thread::sleep(Duration::from_secs(3));
        Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    });
    let took = began.elapsed();
    assert_eq!(
        ended.map(drop),
        Err("git did not end within 4 seconds".to_owned())
    );
    assert!(
        (Duration::from_millis(3900)..Duration::from_millis(5500)).contains(&took),
        "a start of 3 s and a limit of 4 s took {took:?}"
    );
    let environ = Environ::new();
    let mut reader = Reader {
        environ: &environ,
        top: Path::new("/"),
        limit: Duration::from_millis(100),
        grace: Duration::from_millis(100),
        start: late,
        said: Vec::new(),
    };
    let began = Instant::now();
    assert!(reader.git(&[]).is_none());
    assert_eq!(
        String::from_utf8_lossy(&reader.said),
        "lane-read: cleanup timeout: git gave no answer within 0.2 seconds of its start\n"
    );
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
}
