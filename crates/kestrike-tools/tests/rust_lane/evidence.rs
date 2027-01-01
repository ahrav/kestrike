//! Each case runs the full lane script in a scratch repository seeded with evidence representing a prior run.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::pre_push_checks::push::{top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane_deadline::{cut, lane_script};
use crate::rust_lane_hosts::{lane_copy, uname};

use super::Lane;
use super::commit::{SCRIPT, checkout, moving, record, tooled};
use super::fixture::git;
use super::tool::{evidenced, homes};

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
    script_at(lane, root, &top().join(SCRIPT), words)
}

fn script_at(lane: &Lane, root: &Path, script: &Path, words: &[&str]) -> Command {
    let mut command = lane.lane(root, script, words);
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

/// The lanes that [`judged`] starts, each by its words: every lane of the script's dispatch that records its commit
/// through `commit_record`, the two ISA qualification lanes among them, but for `fis` and `plants`, which no case of
/// this file starts.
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

/// The machines that [`judged`] presents to a lane through `uname -m`, one start for each, where the lane reads the
/// machine ahead of its first tool; `None` is the host's own `uname`. `tsan` and `litmus` end ahead of their first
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

/// The CPU facts that [`judged`] gives an ISA lane in the place of the host's: the head of a processor record's line
/// of features, and behind it the features that the lane's inventory row asks for, in the row's order.
fn facts(lane: &str) -> Option<(&'static str, &'static str)> {
    match lane {
        "isa-x86-64" => Some((
            "flags\t\t: fpu",
            "sse4_2 pclmulqdq avx512f avx512bw vpclmulqdq",
        )),
        "isa-aarch64" => Some((
            "Features\t: fp",
            "asimd crc32 aes pmull sha1 sha2 sha3 atomics",
        )),
        _ => None,
    }
}

/// The programs outside the launcher that do a judged lane's work and that the script or a tool starts by name. Each
/// stands on the lane's `PATH` as a [`recorder`] that ends with 1.
const WORK: [&str; 13] = [
    "cargo",
    "rustc",
    "pkg-config",
    "herd7",
    "llvm-symbolizer",
    "llvm-dis-22",
    "llvm-cxxfilt-22",
    "llvm-objdump-22",
    "nm",
    "curl",
    "unzip",
    "tar",
    "cpio",
];

/// The script of a recorder of `program` for one start of a lane in `root`. It appends a line to `trace` of the lane's
/// scratch directory: the first line that the evidence's `commit.txt` holds at the program's start, or nothing where
/// none stands, then a tab, and the program with its words, and with `< Cargo.lock` where its standard input is that
/// file of the checkout. Then it runs `then`. It names its files by their paths and writes the line with Bash's own
/// builtins, since the launcher and the tool `native-install` clear the environment of what they start.
fn recorder(lane: &Lane, root: &Path, program: &str, then: &str) -> String {
    let [commit, lock, trace] = [
        root.join("evidence/commit.txt"),
        root.join("Cargo.lock"),
        lane.path("trace"),
    ]
    .map(|path| shell_word(&path));
    format!(
        "#!/bin/bash\nat= from=\nread -r at 2> /dev/null < {commit} || :\n\
         [ ! /dev/stdin -ef {lock} ] || from=' < Cargo.lock'\n\
         printf '%s\\t%s\\n' \"$at\" \"{program}${{*:+ $*}}$from\" >> {trace}\n{then}\n"
    )
}

/// The script's bootstrap: each start that it makes ahead of a lane's commit record and that a [`recorder`] sees, in
/// order. On every road the launcher starts the reader that checks `EVIDENCE`, and the supervisor of each of the five
/// Git reads that `commit_record` makes the record of. An ISA lane also asks the launcher for its inventory row, and
/// the QEMU lane for the check of its provisioned paths. For each of its starts the launcher builds the tools' binary:
/// it puts three questions to `rustup`, and runs the pinned toolchain's `rustc` and Cargo by their paths, which no
/// recorder sees. Where the checkout has a `Cargo.lock`, one digest of it stands behind the first of them. A start
/// stands here up to its first path in the checkout, and the last question to `rustup` up to its first option.
fn bootstrap(lane: &str, locked: bool) -> Vec<String> {
    let launched = |words: &str| {
        [
            format!("tool.sh {words}"),
            "rustup show".to_owned(),
            "rustup toolchain list".to_owned(),
            "rustup which".to_owned(),
        ]
    };
    let asked = match lane {
        "isa-x86-64" | "isa-aarch64" => Some(format!("lane-read isa {lane}")),
        "qemu" => Some("lane-read provisioned-apart".to_owned()),
        _ => None,
    };
    (launched("lane-read evidence lane").into_iter())
        .chain(locked.then(|| "sha256sum < Cargo.lock".to_owned()))
        .chain(asked.iter().flat_map(|words| launched(words)))
        .chain((0..5).flat_map(|_| launched("lane-supervise 60s git -C")))
        .collect()
}

/// Starts each lane of [`JUDGED`] on each of its [`machines`], in a checkout of its own with a tracked `Cargo.lock` or
/// with none, over an evidence directory whose `commit.txt` names the parent of the checkout's commit. It holds what
/// the script guarantees of its order: ahead of its commit record a lane starts the [`bootstrap`] and no other program
/// that a recorder sees, each of its starts once for each time it stands there, and every start behind it reads the
/// lane's own commit in `commit.txt`. So no program that does a lane's work, [`WORK`], `rustup` at another word than
/// the launcher's three or any other word of the launcher, starts ahead of the record. That the bootstrap itself
/// starts while the earlier commit still stands, or none, is the script's order, and no fault to this case.
///
/// The bootstrap's programs are the real ones: the recorders of the launcher, of `sha256sum` and of the launcher's
/// three questions to `rustup` start the checkout's own launcher and the host's own programs with the words they got,
/// and so the tools' readers, the supervisor and Git answer the lane. `uname -m` alone is answered by the case, where
/// [`machines`] names one. An ISA lane runs a copy of the script whose one change is the file of CPU facts, and its
/// summary must name each feature of its row, so the list that it held those facts against was not empty.
///
/// The case does not hold the start of a program that has no recorder. Ahead of the record the script starts such
/// programs itself: `uname`, `awk` and the shell's file utilities, and under the launcher Git and, by their paths, the
/// pinned `rustc` and Cargo. So a start by a path, or of another program than the recorded ones, goes unseen here at
/// any place. Nor does the case hold anything of a lane that writes no record, as over a checkout with a change.
fn judged(locked: bool) {
    let started = JUDGED.into_iter().flat_map(|words| {
        let machines = machines(words[0]).iter();
        machines.map(move |machine| (words, *machine))
    });
    for (words, machine) in started {
        let lane = Lane::new();
        let root = checkout(&lane, "judged");
        if locked {
            fs::write(root.join("Cargo.lock"), "version = 4\n").expect("the lock");
            git(&lane, &root, &["add", "Cargo.lock"]);
        }
        let second = ["commit", "-q", "--allow-empty", "-m", "the second commit"];
        git(&lane, &root, &second);
        let [head, parent] =
            ["HEAD", "HEAD^"].map(|commit| git(&lane, &root, &["rev-parse", commit]));
        fs::write(root.join("evidence/commit.txt"), format!("{parent}\n")).expect("the record");

        fs::create_dir(root.join("scripts")).expect("the scripts directory is made");
        let inventory = "scripts/test-inventory.json";
        symlink(top().join(inventory), root.join(inventory)).expect("the inventory's link");
        let real = |program: &Path| format!("exec {} \"$@\"", shell_word(program));
        let launcher = format!(
            "exec /bin/bash {} \"$@\"",
            shell_word(&top().join("scripts/tool.sh"))
        );
        let asked = format!(
            "case \"$*\" in show | 'toolchain list' | 'which --toolchain '*' cargo') {} ;; esac\nexit 1",
            real(&which("rustup"))
        );
        let recorded = |at: PathBuf, program: &str, then: &str| {
            executable(&at.join(program), &recorder(&lane, &root, program, then));
        };
        recorded(root.join("scripts"), "tool.sh", &launcher);
        recorded(lane.bin(), "sha256sum", &real(&which("sha256sum")));
        recorded(lane.bin(), "rustup", &asked);
        for program in WORK {
            recorded(lane.bin(), program, "exit 1");
        }
        if let Some(machine) = machine {
            uname(&lane.bin(), machine);
        }

        let (inputs, artifact) = (root.join("guest-inputs.env"), root.join("artifact.json"));
        fs::write(&artifact, "{}\n").expect("the artifact reference");
        let named = format!(
            "KESTRIKE_GUEST_QEMU=/q\nKESTRIKE_GUEST_KERNEL=/k\nKESTRIKE_GUEST_INITRD=/i\nKESTRIKE_GUEST_ARTIFACT={}\n",
            artifact.display()
        );
        fs::write(&inputs, named).expect("the guest's inputs");
        let mut command = match facts(words[0]) {
            Some((line, features)) => {
                let cpu = format!("processor\t: 0\n{line} {features}\n");
                fs::write(lane.path("cpuinfo"), cpu).expect("the CPU facts");
                lane_copy(&lane.path("copy"), &[("/proc/cpuinfo", "../cpuinfo")]);
                script_at(&lane, &root, &lane.path("copy").join(SCRIPT), words)
            }
            None => script(&lane, &root, words),
        };
        command
            .envs(homes())
            .env("KESTRIKE_GUEST_INPUTS", &inputs)
            .env("KANI", "0.68.0");
        let step = lane.run(command);

        let trace = lane.read("trace");
        let shows = format!("{words:?} on {machine:?}: {step:?}\n{trace}");
        let starts: Vec<(&str, &str)> = (trace.lines())
            .map(|line| line.split_once('\t').expect("a recorder's line"))
            .collect();
        let own = starts.iter().position(|(at, _)| *at == head);
        let (ahead, behind) = starts.split_at(own.unwrap_or(starts.len()));
        let checkout = format!(" {}", root.display());
        let opens = |start: &str| {
            let start = start.split(&checkout).next().unwrap_or_default();
            start.split(" --toolchain").next().map(str::to_owned)
        };
        let ahead: Vec<String> = ahead.iter().filter_map(|(_, start)| opens(start)).collect();
        assert_eq!(ahead, bootstrap(words[0], locked), "{shows}");
        assert!(!behind.is_empty(), "no start behind the record: {shows}");
        assert!(behind.iter().all(|(at, _)| *at == head), "{shows}");
        if let (Some((_, features)), Some(machine)) = (facts(words[0]), machine) {
            let held = format!(
                "- {} host {machine} reports every declared feature on every processor: {features}\n",
                words[0]
            );
            assert!(lane.read("summary.md").contains(&held), "{shows}");
        }
    }
}

#[test]
fn a_judged_lane_starts_the_script_s_bootstrap_alone_ahead_of_its_commit_record() {
    judged(true);
}

#[test]
fn a_judged_lane_of_a_checkout_with_no_lock_starts_the_bootstrap_alone_ahead_of_its_commit_record()
{
    judged(false);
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
