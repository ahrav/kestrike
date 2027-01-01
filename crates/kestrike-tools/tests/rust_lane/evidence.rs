//! Each case runs the full lane script in a scratch repository seeded with evidence representing a prior run.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use crate::pre_push_checks::push::{top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane_deadline::{cut, lane_script};
use crate::rust_lane_hosts::uname;

use super::Lane;
use super::commit::{SCRIPT, checkout, moving, record, tooled};
use super::fixture::git;
use super::tool::evidenced;

const KEPT: &str = "toolchains.txt";

const SUITE: [&str; 15] = [
    "report.json",
    "receipt.json",
    "selection.json",
    "commit.txt",
    "exit.txt",
    "failure.txt",
    "run.txt",
    "pins.txt",
    "list.txt",
    "ignored.txt",
    "loom-env.txt",
    "contract.txt",
    "unheld.txt",
    "peak-rss.txt",
    "lab-test.txt",
];

const CHECKER: [&str; 5] = [
    "report.json",
    "receipt.json",
    "failure.txt",
    "credit.json",
    "exit.txt",
];

const TLC: [&str; 15] = [
    "results.json",
    "tlc.argv",
    "tlc.exit",
    "tlc.txt",
    "tlctools.txt",
    "identity.txt",
    "identity.json",
    "pins.txt",
    "report.json",
    "receipt.json",
    "credit.json",
    "exit.txt",
    "failure.txt",
    "commit.txt",
    "tlc/results.json",
];

fn lanes() -> [(&'static [&'static str], &'static [&'static str]); 9] {
    [
        (&["workspace"], &SUITE),
        (&["loom", "a_module"], &SUITE),
        (&["tlc", "pr"], &TLC),
        (&["verus"], &CHECKER),
        (&["genmc", "pr"], &CHECKER),
        (&["kani-compare", "a_harness"], &CHECKER[..4]),
        (&["tag-compare-x86-64"], &CHECKER[..3]),
        (&["tag-compare-aarch64"], &CHECKER[..3]),
        (&["barriers"], &CHECKER[..3]),
    ]
}

fn script(lane: &Lane, root: &Path, words: &[&str]) -> Command {
    let mut command = lane.lane(root, &top().join(SCRIPT), words);
    command
        .env("EVIDENCE", root.join("evidence"))
        .env("HOME", root.join("home"))
        .env("GIT_CEILING_DIRECTORIES", lane.dir());
    command
}

fn seeded(root: &Path, records: &[&str]) {
    let evidence = root.join("evidence");
    for name in records.iter().chain(&[KEPT]) {
        let path = evidence.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, format!("{name} of an earlier run\n")).expect("the record is written");
    }
}

fn listed(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .map(|name| name.into_string().expect("the name is UTF-8"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_start_over_a_record_that_git_tracks_or_cannot_rule_out_ends_with_every_record_kept() {
    let lane = Lane::new();
    let mut cases = 0;
    for (words, records) in lanes() {
        for (tracked, state) in records.iter().map(|name| (name, "read")).chain(
            ["torn", "headless", "nested", "dangling", "owned"]
                .map(|state| (&"receipt.json", state)),
        ) {
            cases += 1;
            let outer = checkout(&lane, &format!("case-{cases}"));
            let root = match state {
                "nested" | "dangling" => checkout(&lane, &format!("case-{cases}/inner")),
                _ => outer.clone(),
            };
            evidenced(&root);
            let evidence = root.join("evidence");
            seeded(&root, records);
            let named = format!("evidence/{tracked}");
            git(&lane, &root, &["add", "--force", &named]);
            git(&lane, &root, &["commit", "-q", "-m", "a tracked record"]);
            fs::write(evidence.join(tracked), "an edit of the user\n").expect("an edit");
            let before = listed(&evidence);
            let mut command = script(&lane, &root, words);
            let (at, held) = (root.display(), evidence.display());
            let unnamed = format!("git rev-parse --git-dir could not name a directory at {at} for");
            let mut reason = format!("{unnamed} {held}, whose records a lane writes and removes");
            match state {
                "torn" => {
                    fs::write(root.join(".git/index"), "torn\n").expect("a torn index");
                    reason = reason.replace(&unnamed, "git ls-files could not list");
                }
                "headless" => fs::write(root.join(".git/HEAD"), "torn\n").expect("a torn HEAD"),
                "nested" | "dangling" => {
                    let (inner, outer) = (root.join(".git"), outer.join(".git"));
                    if state == "nested" {
                        fs::write(inner.join("HEAD"), "torn\n").expect("a torn HEAD");
                    } else {
                        fs::remove_dir_all(&inner).expect("the repository leaves");
                        symlink(root.join("absent"), &inner).expect("a link to nothing");
                    }
                    reason = format!(
                        "a lane writes and removes its records under EVIDENCE, and at {at} git \
                         rev-parse --git-dir names {}, neither the entry .git there nor the \
                         directory that entry's gitdir line names, so Git lists the tracked \
                         entries of another repository than the one at {at}",
                        outer.display()
                    );
                }
                "owned" => drop(command.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")),
                _ => {
                    reason = format!(
                        "a lane writes and removes its records under EVIDENCE, and Git tracks {named} under {held}"
                    );
                }
            }
            let step = lane.run(command);
            let shows = format!("{words:?} {tracked} {state}: {step:?}");
            assert_eq!(step.code, Some(2), "{shows}");
            let said = format!("{}: {reason}\n", words[0]);
            assert!(step.stderr.ends_with(&said), "{shows}");
            assert_eq!(listed(&evidence), before, "{shows}");
            for name in records {
                let kept = match name == tracked {
                    true => "an edit of the user\n".to_owned(),
                    false => format!("{name} of an earlier run\n"),
                };
                assert_eq!(read(&evidence.join(name)), Some(kept), "{name}: {shows}");
            }
        }
    }
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

#[test]
fn a_start_removes_every_untracked_record_ahead_of_its_lock_digest() {
    let lane = Lane::new();
    let seen = lane.path("seen");
    executable(
        &lane.bin().join("sha256sum"),
        "#!/bin/bash\nls \"$EVIDENCE\" > \"$SEEN\"\nexit 19\n",
    );
    for (at, (words, records)) in lanes().into_iter().enumerate() {
        for repository in [true, false] {
            let root = checkout(&lane, &format!("start-{at}-{repository}"));
            evidenced(&root);
            if !repository {
                fs::remove_dir_all(root.join(".git")).expect("the repository leaves");
            }
            fs::write(root.join("Cargo.lock"), "# locked\n").expect("the lock");
            seeded(&root, records);
            let mut command = script(&lane, &root, words);
            command.env("SEEN", &seen);
            let step = lane.run(command);
            let shows = format!("{words:?} in a repository: {repository}: {step:?}");
            assert_eq!(step.code, Some(1), "{shows}");
            assert_eq!(read(&seen), Some(format!("{KEPT}\n")), "{shows}");
            fs::remove_file(&seen).expect("the listing leaves");
        }
    }
}

#[test]
fn the_workspace_and_the_loom_lane_record_their_commit_ahead_of_their_first_command() {
    let lane = Lane::new();
    let seen = lane.path("seen");
    let loom = &["loom", "a_module"][..];
    for (words, hard) in [(&["workspace"][..], false), (loom, false), (loom, true)] {
        let root = tooled(&lane, &format!("first-{}-{hard}", words[0]));
        // The lane asks `pkg-config` through the reader, which starts it without its caller's
        // variables, so each probe names the two files by their paths.
        let probe = format!(
            "#!/bin/bash\n[ -e {seen} ] || cat {commit} > {seen}\nexit ",
            seen = shell_word(&seen),
            commit = shell_word(&root.join("evidence/commit.txt"))
        );
        executable(&lane.bin().join("pkg-config"), &format!("{probe}1\n"));
        executable(&lane.bin().join("rustc"), &format!("{probe}0\n"));
        let head = git(&lane, &root, &["rev-parse", "HEAD"]);
        seeded(&root, &SUITE);
        let outside = root.join("outside.txt");
        fs::write(&outside, "kept\n").expect("a file outside the evidence");
        let environment = root.join("evidence/loom-env.txt");
        fs::remove_file(&environment).expect("the record leaves");
        match hard {
            true => fs::hard_link(&outside, &environment).expect("a hard link"),
            false => symlink(&outside, &environment).expect("a symbolic link"),
        }
        let mut command = script(&lane, &root, words);
        command.env("STUB_EXIT", "1");
        let step = lane.run(command);
        let shows = format!("{words:?} over a hard link: {hard}: {step:?}");
        assert_eq!(step.code, Some(1), "{shows}");
        assert_eq!(read(&seen), Some(format!("{head}\n")), "{shows}");
        fs::remove_file(&seen).expect("the probe's record leaves");
        assert_eq!(read(&outside).as_deref(), Some("kept\n"), "{shows}");
        if words == loom {
            let made = fs::symlink_metadata(&environment).expect("the lane's own record");
            assert!(made.is_file() && made.len() == 0, "{shows}");
        }
    }
}

/// The lanes that the case below starts, each by its words: every lane of the script's dispatch that records its
/// commit through `commit_record`, the two ISA qualification lanes among them, but for `fis` and `plants`, which no
/// case of this file starts.
const JUDGED: [&[&str]; 28] = [
    &["preflight"],
    &["workspace"],
    &["long-run"],
    &["campaigns"],
    &["search"],
    &["search-nightly"],
    &["isa-x86-64"],
    &["isa-aarch64"],
    &["loom", "a_module"],
    &["miri"],
    &["sweep"],
    &["asan"],
    &["tsan"],
    &["litmus"],
    &["qemu"],
    &["rc11"],
    &["verus"],
    &["genmc", "pr"],
    &["kani", "pr"],
    &["kani-compare", "a_harness"],
    &["tlc", "pr"],
    &["fuzz"],
    &["fuzz-smoke"],
    &["quarantine"],
    &["hardware"],
    &["barriers"],
    &["tag-compare-x86-64"],
    &["tag-compare-aarch64"],
];

/// The machines that the case below presents to a lane through `uname -m`, one start for each, where the lane reads
/// the machine ahead of its first tool; `None` is the host's own `uname`. `tsan` and `litmus` end ahead of their first
/// tool on any machine but AArch64, and each ISA lane on any machine but its own. `asan` reads the machine ahead of
/// its commit record and takes both, so it is started on both.
fn machines(lane: &str) -> &'static [Option<&'static str>] {
    match lane {
        "tsan" | "litmus" | "isa-aarch64" => &[Some("aarch64")],
        "isa-x86-64" => &[Some("x86_64")],
        "asan" => &[Some("x86_64"), Some("aarch64")],
        _ => &[None],
    }
}

/// Each lane of [`JUDGED`] writes its commit record ahead of its first tool, in an evidence directory that holds the
/// record of another commit: the first tool that starts reads the lane's own commit there. Two starts stand ahead of
/// a record by the script's own order and are answered, not probed. The script takes the digest of the checkout's
/// tracked `Cargo.lock` at its start, ahead of every dispatch: the stand-in for `sha256sum` answers a digest of that
/// file with the host's tool and is a probe at every other start, and each lane's run must have asked it. An ISA lane
/// asks the launcher for its inventory row, `lane-read isa`, ahead of its record: the launcher answers the lane's
/// architecture with no feature, so the case holds such a lane from behind that read.
#[test]
fn each_judged_lane_records_its_commit_ahead_of_its_first_tool_in_an_evidence_of_another() {
    let lane = Lane::new();
    let seen = lane.path("seen");
    let first = "[ -e \"$SEEN\" ] || cat \"$EVIDENCE/commit.txt\" > \"$SEEN\" 2>/dev/null";
    let failing = format!("#!/bin/bash\n{first}\nexit 1\n");
    for program in [
        "cargo",
        "rustc",
        "rustup",
        "pkg-config",
        "herd7",
        "llvm-symbolizer",
    ] {
        executable(&lane.bin().join(program), &failing);
    }
    let digest = format!(
        "#!/bin/bash\nif [ $# -eq 0 ] && [ /dev/stdin -ef \"$LOCK\" ]; then\n  : > \"$SEEN.lock\"\n  exec {}\nfi\n{first}\nexit 1\n",
        shell_word(&which("sha256sum"))
    );
    executable(&lane.bin().join("sha256sum"), &digest);
    let asked = lane.path("seen.lock");
    let launcher = format!(
        "#!/bin/bash\ncase \"$1 ${{2-}}\" in\n  'lane-read evidence') exit 0 ;;\n  \
         'lane-read provisioned-apart') exit 0 ;;\n  \
         'lane-read isa') case $3 in isa-x86-64) echo x86_64 ;; isa-aarch64) echo aarch64 ;; esac; exit 0 ;;\n  \
         'lane-supervise '*) case $3 in git) shift 2; exec \"$@\" ;; esac ;;\nesac\n{first}\nexit 1\n"
    );
    let started = JUDGED.into_iter().flat_map(|words| {
        let machines = machines(words[0]).iter();
        machines.map(move |machine| (words, *machine))
    });
    for (at, (words, machine)) in started.enumerate() {
        match machine {
            Some(machine) => uname(&lane.bin(), machine),
            None => drop(fs::remove_file(lane.bin().join("uname"))),
        }
        let root = checkout(&lane, &format!("judged-{at}"));
        let lock = root.join("Cargo.lock");
        fs::write(&lock, "version = 4\n").expect("the lock");
        git(&lane, &root, &["add", "Cargo.lock"]);
        git(&lane, &root, &["commit", "-q", "-m", "the lock"]);
        fs::create_dir(root.join("scripts")).expect("the scripts directory is made");
        executable(&root.join("scripts/tool.sh"), &launcher);
        let inputs = root.join("evidence/../guest-inputs.env");
        let named = "KESTRIKE_GUEST_QEMU=/q\nKESTRIKE_GUEST_KERNEL=/k\nKESTRIKE_GUEST_INITRD=/i\n";
        let artifact = root.join("artifact.json");
        fs::write(&artifact, "{}\n").expect("the artifact reference");
        let named = format!("{named}KESTRIKE_GUEST_ARTIFACT={}\n", artifact.display());
        fs::write(&inputs, named).expect("the guest's inputs");
        let head = git(&lane, &root, &["rev-parse", "HEAD"]);
        seeded(&root, &["commit.txt"]);
        let mut command = script(&lane, &root, words);
        command
            .env("SEEN", &seen)
            .env("LOCK", &lock)
            .env("KESTRIKE_GUEST_INPUTS", &inputs)
            .env("KANI", "0.68.0")
            .env("TMPDIR", lane.dir());
        let step = lane.run(command);
        let shows = format!("{words:?} on {machine:?}: {step:?}");
        assert_ne!(step.code, Some(0), "{shows}");
        assert_eq!(read(&seen), Some(format!("{head}\n")), "{shows}");
        fs::remove_file(&seen).expect("the first tool's reading leaves");
        assert!(
            asked.exists(),
            "premise: the start took the lock's digest: {shows}"
        );
        fs::remove_file(&asked).expect("the digest's mark leaves");
    }
}

#[test]
fn a_lane_started_with_git_pointed_elsewhere_records_the_commit_of_its_own_checkout() {
    let lane = Lane::new();
    let root = tooled(&lane, "own");
    let other = tooled(&lane, "other");
    git(&lane, &other, &["commit", "-q", "--amend", "-m", "another"]);
    let tree = |root: &Path| git(&lane, root, &["rev-parse", "HEAD^{tree}"]);
    assert_eq!(tree(&root), tree(&other), "premise: one tree under both");
    let own = git(&lane, &root, &["rev-parse", "HEAD"]);
    assert_ne!(own, git(&lane, &other, &["rev-parse", "HEAD"]));
    let empty = lane.path("empty");
    fs::create_dir(&empty).expect("an empty directory");
    let (foreign, absent) = (other.join(".git"), empty.join("index"));
    for pointed in [
        &[("GIT_DIR", &foreign), ("GIT_WORK_TREE", &root)][..],
        &[("GIT_WORK_TREE", &other)],
        &[("GIT_COMMON_DIR", &foreign)],
        &[("GIT_OBJECT_DIRECTORY", &empty)],
        &[("GIT_INDEX_FILE", &absent)],
    ] {
        seeded(&root, &TLC);
        let mut command = script(&lane, &root, &["tlc", "pr"]);
        command.envs(pointed.iter().copied());
        let step = lane.run(command);
        assert_eq!(step.code, Some(0), "{pointed:?}: {step:?}");
        assert_eq!(record(&root), Some(format!("{own}\n")), "{pointed:?}");
    }
}

#[test]
fn a_tlc_lane_writes_its_0_behind_every_check_of_the_lock_and_the_checkout() {
    let lane = Lane::new();
    let moved = moving();
    let locked = "echo '# resolved' >> Cargo.lock";
    let left = "the checkout left the commit the lane started on, ";
    let lock = "Cargo.lock changed during the lane";
    let refused = "the TLC judgment refused: a reason";
    let linked = "ln -s \"$PWD/kept.txt\" \"$EVIDENCE/exit.txt\"";
    for program in ["sha256sum", "git"] {
        let real = shell_word(&which(program));
        let seen = format!(
            "#!/bin/bash\n[ ! -e \"$EVIDENCE/judge-ran\" ] || [ ! -e \"$EVIDENCE/exit.txt\" ] || : > \"$EVIDENCE/early\"\nexec {real} \"$@\"\n"
        );
        executable(&lane.bin().join(program), &seen);
    }
    for (name, variable, value, judged, end, reason) in [
        ("clean", "AT_JUDGE", ":", true, Some("0\n"), ""),
        ("refused", "AT_JUDGE", "exit 1", true, Some("1\n"), refused),
        ("moves-ahead", "AT_CHECK", &moved, false, None, left),
        ("moves-behind", "AT_JUDGE", &moved, true, None, left),
        ("lock-ahead", "AT_CHECK", locked, false, None, lock),
        ("lock-behind", "AT_JUDGE", locked, true, None, lock),
        (
            "linked",
            "AT_JUDGE",
            linked,
            true,
            Some("kept\n"),
            "rust-lane.sh failed at line ",
        ),
    ] {
        let root = tooled(&lane, name);
        let evidence = root.join("evidence");
        fs::write(root.join("Cargo.lock"), "# locked\n").expect("the lock");
        fs::write(root.join("kept.txt"), "kept\n").expect("the target of a link");
        seeded(&root, &TLC);
        let head = git(&lane, &root, &["rev-parse", "HEAD"]);
        let mut command = script(&lane, &root, &["tlc", "pr"]);
        command.env(variable, value);
        let step = lane.run(command);
        let failed = !reason.is_empty();
        assert_eq!(step.code, Some(i32::from(failed)), "{name}: {step:?}");
        assert_eq!(evidence.join("judge-ran").exists(), judged, "{name}");
        assert_eq!(read(&evidence.join("exit.txt")).as_deref(), end, "{name}");
        let early = evidence.join("early").exists();
        assert_eq!(early, value == linked, "{name}: an end ahead of a check");
        let failure = read(&evidence.join("failure.txt"));
        assert_eq!(failure.is_some(), failed, "{name}: {failure:?}");
        let failure = failure.unwrap_or_default();
        assert!(failure.starts_with(reason), "{name}: {failure}");
        let recorded = (reason != left).then(|| format!("{head}\n"));
        assert_eq!(record(&root), recorded, "{name}");
    }
    let script = lane_script();
    let zero = |line: &&str| line.contains(r"printf '0\n'") && line.contains("/exit.txt");
    let zeros: Vec<&str> = script.lines().filter(zero).collect();
    let end: Vec<&str> = script.lines().rev().skip(3).take(4).collect();
    let created = "[ \"$LANE_WORD\" = quint ] || set -C";
    assert_eq!(end, [zeros[0], created, "commit_check", "lock_check"]);
    assert_eq!(zeros.len(), 1, "{zeros:?}");
    for lane in ["rc11", "kani", "genmc", "verus", "tlc", "quint_judge"] {
        let body = cut(&script, &[lane]);
        assert!(body.ends_with("\n  LANE_JUDGED=1\n}\n"), "{lane}: {body}");
        let lines: Vec<&str> = body.lines().collect();
        for pair in lines.windows(2) {
            let ends = pair[0].contains("printf") && pair[0].contains("$EVIDENCE/exit.txt\"");
            let next = pair[1].trim_start();
            let next = next.trim_start_matches("[ -f \"$EVIDENCE/report.json\" ] ");
            let fails = next.starts_with("fail \"") || next.starts_with("|| fail \"");
            assert!(!ends || fails, "{lane}: {pair:?}");
        }
    }
}

#[test]
fn a_stopped_or_failed_summary_leaves_the_end_that_its_lane_recorded() {
    let lane = Lane::new();
    for (name, at, code, red) in [
        ("stopped", "kill -TERM \"$PPID\"", 143, None),
        (
            "failed",
            "echo '# resolved' >> Cargo.lock",
            1,
            Some("- red: Cargo.lock changed during the lane; "),
        ),
    ] {
        let root = tooled(&lane, name);
        fs::write(root.join("Cargo.lock"), "# locked\n").expect("the lock");
        seeded(&root, &["receipt.json"]);
        fs::write(root.join("evidence/exit.txt"), "0\n").expect("the lane's end");
        let before = listed(&root.join("evidence"));
        let summary = root.join("summary.md");
        let mut command = script(&lane, &root, &["summary", "tlc", "pr"]);
        command
            .env("GITHUB_STEP_SUMMARY", &summary)
            .env("AT_SUMMARY", at);
        let step = lane.run(command);
        assert_eq!(step.code, Some(code), "{name}: {step:?}");
        assert_eq!(listed(&root.join("evidence")), before, "{name}: {step:?}");
        let end = read(&root.join("evidence/exit.txt"));
        assert_eq!(end.as_deref(), Some("0\n"), "{name}: {step:?}");
        let said = read(&summary).unwrap_or_default();
        assert!(said.starts_with(red.unwrap_or_default()), "{name}: {said}");
        assert_eq!(said.is_empty(), red.is_none(), "{name}: {said}");
    }
}
