use std::process::Command;

use kestrike_tools::hook::{Failure, Plan};
use kestrike_tools::text::Text;

use super::lines::{fixture, line};
use super::push::{
    ADMISSION, ADMIT, ARGUMENTS, Fixture, Run, VERUS_PACKAGE, ZERO, executable, fresh,
    reconcile_line, top, which,
};
use super::repository::{child, id};
use super::sent::tracks_an_unrelated_root;

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const REFUSED: &str = "echo 'fatal: refused by the stand-in' >&2; exit 128";

/// The pre-push tool reads the quoted `"--base"` in these argument rules as the sign that the tool's
/// `admit` takes `--base`.
pub(super) fn taught() -> String {
    format!("{ARGUMENTS}const BASE: &str = \"--base\";\n")
}

pub(super) fn words(base: &str) -> String {
    format!("{ADMIT} --base {base}")
}

/// `admits` asserts that `run` announced and started the receipt admissions `commands`, in order,
/// and that it exits 1 where it started one, since the tool's image refuses the fixture's tree, and
/// 0 where it started none.
#[track_caller]
fn admits(run: &Run, commands: &[&str]) {
    run.admitted(commands);
    let failed = i32::from(!run.failures().is_empty());
    assert_eq!(run.code, Some(failed), "{}", run.stderr);
    assert_eq!(failed == 0, commands.is_empty(), "{}", run.stderr);
}

fn first_and_head(fx: &Fixture) -> (String, String) {
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(ADMISSION, &taught())]);
    let head = fx.commit(&[("verification/obligations.json", "{}")]);
    (first, head)
}

#[test]
fn admit_names_the_tips_merge_base_with_origin_main_at_a_tip_whose_script_takes_a_base() {
    let fx = Fixture::admitting();
    let plain = fx.commit(&[("verification/control-less.json", "{}")]);
    admits(&fx.push(&[(&plain, &fx.base)]), &[ADMIT]);
    let bare = fx.commit(&[(ADMISSION, &format!("{ARGUMENTS}// edited\n"))]);
    admits(&fx.push(&[(&bare, &fx.base)]), &[ADMIT]);
    let (first, head) = first_and_head(&fx);
    let lacked = "2".repeat(40);
    let based = words(&fx.base);
    for remote in [fx.base.as_str(), &first, ZERO, &lacked] {
        admits(&fx.push(&[(&head, remote)]), &[&based]);
    }
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_failed_admission_with_a_base_is_listed_with_its_base() {
    let fx = Fixture::admitting();
    let (first, head) = first_and_head(&fx);
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(run.answers(), 1, "{}", run.stdout);
    let lines: Vec<&str> = run.stderr.lines().collect();
    let announced = format!("pre-push: {}: {}", &head[..12], words(&fx.base));
    let failed = format!("pre-push: failed: {}", words(&fx.base));
    assert!(lines.contains(&announced.as_str()), "{}", run.stderr);
    assert_eq!(lines.last(), Some(&failed.as_str()), "{}", run.stderr);
    assert_eq!(run.failures().len(), 1, "{}", run.stderr);
}

#[test]
fn the_admission_names_the_merge_base_with_origin_main_where_it_stands() {
    let fx = Fixture::admitting();
    let ahead = fx.commit(&[("crates/plain.rs", "ahead\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &ahead]);
    let (first, head) = first_and_head(&fx);
    let (below, above) = (words(&fx.base), words(&ahead));
    admits(&fx.push(&[(&head, &first)]), &[&below]);
    fx.git(&["merge", "-q", "--no-edit", &ahead]);
    let merged = fx.git(&["rev-parse", "HEAD"]);
    admits(&fx.push(&[(&merged, &head)]), &[]);
    let tip = fx.commit(&[("verification/intake/a-row.json", "{}")]);
    admits(&fx.push(&[(&tip, &merged)]), &[&above]);
    admits(&fx.push(&[(&merged, &head), (&merged, &first)]), &[&above]);
    admits(
        &fx.push(&[(&head, &first), (&tip, &merged)]),
        &[&below, &above],
    );
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), tip);
    admits(&fx.push(&[(&head, &first)]), &[&below]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn admit_names_no_base_without_origin_main_a_shared_history_or_a_script_that_takes_one() {
    let fx = Fixture::admitting();
    let untaught = fx.commit(&[("verification/obligations.json", "{}")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let single = fx.commit(&[(ADMISSION, &format!("{ARGUMENTS}BASE = '--base'\n"))]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(ADMISSION, &taught())]);
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), first);
    admits(&fx.push(&[(&untaught, &fx.base)]), &[ADMIT]);
    admits(&fx.push(&[(&first, &untaught)]), &[&words(&fx.base)]);
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), first);
    admits(&fx.push(&[(&single, &untaught)]), &[ADMIT]);
    let root = fx.git(&["commit-tree", EMPTY_TREE, "-m", "an unrelated root"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &root]);
    admits(&fx.push(&[(&first, &untaught)]), &[ADMIT]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    admits(&fx.push(&[(&first, &untaught)]), &[ADMIT]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let run = fx.push(&[(&first, ZERO)]);
    admits(&run, &[ADMIT]);
    assert!(run.reconciled(&first), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

fn placed(run: &Run, tip: &str, base: &str) -> bool {
    let announced = |command: &str| {
        run.stderr
            .find(&format!("pre-push: {}: {command}\n", &tip[..12]))
    };
    let selection = announced("bash scripts/tool.sh select-tests check");
    let admission = announced(&words(base));
    let reconciliation = run.stderr.find(&reconcile_line(tip));
    selection.is_some() && selection < admission && admission < reconciliation
}

#[test]
fn admit_with_a_base_keeps_its_place_between_selection_and_reconciliation() {
    let fx = Fixture::admitting();
    let head = fx.commit(&[
        (ADMISSION, &taught()),
        ("scripts/test-inventory.json", "{}"),
        (VERUS_PACKAGE, "// edited\n"),
    ]);
    let based = words(&fx.base);
    let run = fx.push(&[(&head, &fx.base)]);
    admits(&run, &[&based]);
    assert!(placed(&run, &head, &fx.base), "{}", run.stderr);
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    fx.clear();
    let run = fx.push(&[(&head, &fx.base), (&head, ZERO)]);
    admits(&run, &[&based]);
    assert!(placed(&run, &head, &fx.base), "{}", run.stderr);
    assert!(run.reconciled(&head), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// `image` is the argument vector of a child of the process `parent` whose third word is `tool`, as
/// `/proc` holds it, or `None` while no child has that word. The child's record names `parent` before
/// and after the read of its argument vector.
#[cfg(target_os = "linux")]
fn image(parent: u32, tool: &str) -> Option<Vec<String>> {
    use crate::process_support::Stat;
    let parent = libc::pid_t::try_from(parent).ok()?;
    let child = |pid| matches!(Stat::read(pid), Ok(Some(stat)) if stat.parent == parent);
    let listed = std::fs::read_dir("/proc").expect("the process table lists");
    for entry in listed.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|name| name.parse().ok()) else {
            continue;
        };
        if !child(pid) {
            continue;
        }
        let Ok(line) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let mut argv: Vec<String> = line
            .split(|byte| *byte == 0)
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect();
        argv.pop();
        if argv.get(2).map(String::as_str) == Some(tool) && child(pid) {
            return Some(argv);
        }
    }
    None
}

/// The hook sets the admission's `argv[0]` to `/proc/self/exe`, `argv[1]` to the worktree's path and
/// `argv[2..4]` to `verify-receipts`, `admit`. Where the tip's argument rules take a base, `--base`
/// and the merge base follow as two further arguments. The tip holds a link at `scripts` to a
/// directory outside the repository whose `test-inventory.json` is a FIFO. The image blocks while
/// opening the FIFO for reading until the case opens the write end, and the case reads the image's
/// argument vector from `/proc` before it does. The image then reads an empty inventory through the
/// FIFO and crashes. The weakened-test scan refuses the link, so the push lists the scan and
/// then the admission as its failures.
#[cfg(target_os = "linux")]
#[test]
fn the_admission_s_image_starts_with_the_tip_s_worktree_the_tool_s_words_and_the_base() {
    use super::push::{directory, finished, waited};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let fx = Fixture::admitting();
    let held = fx.temp.join("held");
    directory(&held, 0o700);
    let fifo = held.join("test-inventory.json");
    let named = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    let target = held.to_str().expect("the fixture's path is UTF-8");
    let bare = fx.link("scripts", target);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(ADMISSION, &taught())]);
    let head = fx.link("scripts", target);
    let parents = [
        fx.tmp.clone(),
        std::fs::canonicalize(&fx.tmp).expect("the tool's TMPDIR resolves"),
    ];
    let rows = [
        (&bare, &fx.base, vec![]),
        (&head, &first, vec!["--base", fx.base.as_str()]),
    ];
    for (tip, remote, based) in rows {
        let tool = fx.start(&Fixture::input(&[(tip, remote)]));
        let mut argv = None;
        let found = waited(|| {
            argv = image(tool.id(), "verify-receipts");
            argv.is_some()
        });
        let released = waited(|| {
            std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo)
                .is_ok()
        });
        let run = finished(tool);
        assert!(found, "{based:?}: no image waits: {}", run.stderr);
        assert!(released, "{based:?}: no image opens the FIFO");
        let argv = argv.expect("the image's argument vector is read");
        let tree = std::path::Path::new(&argv[1]);
        assert!(
            parents.iter().any(|parent| tree.parent() == Some(parent)),
            "{argv:?}"
        );
        assert_eq!(argv[0], "/proc/self/exe", "{argv:?}");
        assert_eq!(argv[2..4], ["verify-receipts", "admit"], "{argv:?}");
        assert_eq!(argv[4..], based, "{argv:?}");
        let command = [&[ADMIT][..], &based].concat().join(" ");
        admits(&run, &[&command]);
        let scan = format!("scripts/tool.sh scan-weakened-tests --base {remote} --head {tip}");
        assert_eq!(run.failures(), [scan.as_str(), command.as_str()]);
        assert!(fx.ran().is_empty(), "{based:?}: {:?}", fx.ran());
    }
}

#[test]
fn a_failed_read_of_the_base_ends_the_push_before_any_check() {
    let rows = [
        (Some("cat-file --batch"), "git cat-file --batch: "),
        (
            Some("for-each-ref"),
            "git for-each-ref --format=%(refname) refs/remotes/origin/main: ",
        ),
        (None, "git merge-base refs/remotes/origin/main "),
    ];
    for (refused, failed) in rows {
        let fx = Fixture::admitting();
        let (first, head) = first_and_head(&fx);
        let child = fx.commit(&[("notes.txt", "n\n")]);
        admits(&fx.push(&[(&head, &first)]), &[&words(&fx.base)]);
        let expected = if let Some(refused) = refused {
            fx.wrap_git_around(&format!(
                "case \" $* \" in *' {refused} '*) {REFUSED};; esac"
            ));
            format!("pre-push: {failed}fatal: refused by the stand-in")
        } else {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            fx.git(&["update-ref", "refs/remotes/origin/main/child", &fx.base]);
            format!("pre-push: {failed}{head}: ")
        };
        let run = fx.push(&[(&head, &first)]);
        assert_eq!(run.code, Some(2), "{failed:?}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        assert!(last.starts_with(&expected), "{failed:?}: {}", run.stderr);
        run.admitted(&[]);
        admits(&fx.push(&[(&child, &head)]), &[]);
        assert!(fx.ran().is_empty(), "{failed:?}: {:?}", fx.ran());
    }
    let fx = Fixture::admitting();
    let (first, head) = first_and_head(&fx);
    let read = fx.logged(".batch");
    fx.wrap_git_around(&format!(
        "case \" $* \" in *' cat-file --batch '*) if [ -e \"$STUB_LOG.batch\" ]; then {REFUSED}; fi; : > \"$STUB_LOG.batch\";; esac"
    ));
    admits(&fx.push(&[(&head, &first)]), &[&words(&fx.base)]);
    std::fs::remove_file(&read).expect("the first batch read left its mark");
    let run = fx.push(&[(&head, &first), (&head, ZERO)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run.stderr.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("pre-push: git cat-file --batch: fatal: refused by the stand-in"),
        "{}",
        run.stderr
    );
    run.admitted(&[]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn only_an_admitting_line_at_a_tip_whose_script_takes_a_base_reads_origin_main() {
    let fx = Fixture::admitting();
    let untaught = fx.commit(&[("verification/obligations.json", "{}")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let t = fx.commit(&[(ADMISSION, &taught())]);
    let later = fx.commit(&[("notes.txt", "n\n")]);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let listed = "for-each-ref --format=%(refname) refs/remotes/origin/main";
    let rows = [
        (vec![(untaught.as_str(), fx.base.as_str())], None),
        (vec![(t.as_str(), fx.base.as_str())], Some(&t)),
        (
            vec![
                (later.as_str(), fx.base.as_str()),
                (later.as_str(), t.as_str()),
            ],
            Some(&later),
        ),
    ];
    for (pairs, read) in rows {
        fx.clear();
        let run = fx.push(&pairs);
        let expected = if read.is_some() {
            words(&fx.base)
        } else {
            ADMIT.to_owned()
        };
        admits(&run, &[&expected]);
        assert!(fx.ran().is_empty(), "{pairs:?}: {:?}", fx.ran());
        let reads: Vec<String> = fx
            .lines(".git")
            .into_iter()
            .filter(|command| {
                command.starts_with("for-each-ref")
                    || command.starts_with("merge-base ") && command.contains("origin/main")
            })
            .collect();
        let expected = read.map_or_else(Vec::new, |tip| {
            vec![
                listed.to_owned(),
                format!("merge-base refs/remotes/origin/main {tip}"),
            ]
        });
        assert_eq!(reads, expected, "{pairs:?}");
    }
}

/// `point` puts `refs/remotes/origin/main` of the row's repository at `at`, or deletes it for `None`.
fn point(at: Option<&str>) {
    let args = match at {
        Some(at) => vec!["update-ref", "refs/remotes/origin/main", at],
        None => vec!["update-ref", "-d", "refs/remotes/origin/main"],
    };
    let output = Command::new("git")
        .args(&args)
        .output()
        .expect("git starts");
    assert!(output.status.success(), "{args:?}: {output:?}");
}

/// Moving `origin/main` between the two lines gives the later admitting line another base than the
/// first, so the plan keeps the first line's base, `None` included, and a fresh plan of the later line
/// alone shows the moved base.
#[test]
fn the_first_admitting_line_of_a_tip_sets_its_base() {
    if let Some(row) = child() {
        let (base, first, head) = (row.get("BASE"), row.get("FIRST"), row.get("HEAD"));
        let tip = Text::from(head.as_str());
        for (start, moved) in [(Some(base.as_str()), first.as_str()), (None, base.as_str())] {
            point(start);
            let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
            plan.line(&line(&head, &base), |_| {})
                .expect("the first line reads");
            point(Some(moved));
            plan.line(&line(&head, &first), |_| {})
                .expect("the second line reads");
            let kept = plan.admission_base(&tip).map(ToString::to_string);
            assert_eq!(kept.as_deref(), start, "{start:?}");
            let mut alone = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
            alone
                .line(&line(&head, &first), |_| {})
                .expect("the line reads");
            let read = alone.admission_base(&tip).map(ToString::to_string);
            assert_eq!(read.as_deref(), Some(moved), "{start:?}");
        }
        return;
    }
    let (repository, base) = fixture("first-admitting-line");
    let first = repository.commit(&[(ADMISSION, &taught())]);
    let head = repository.commit(&[("verification/obligations.json", "{}")]);
    repository.in_child(
        &id(
            module_path!(),
            "the_first_admitting_line_of_a_tip_sets_its_base",
        ),
        &[("BASE", &base), ("FIRST", &first), ("HEAD", &head)],
    );
}

/// The earlier line makes the tip's entry with no admission, so the failed line's base could reach the
/// plan only through an existing entry; the retry without the refusal shows that the failed line had
/// read that base.
#[test]
fn a_line_that_read_a_base_and_fails_at_its_last_read_leaves_the_plan_as_it_was() {
    if let Some(row) = child() {
        let (base, first, head) = (row.get("BASE"), row.get("FIRST"), row.get("HEAD"));
        let flag = std::path::PathBuf::from(row.get("FLAG"));
        let tip = Text::from(head.as_str());
        let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
        plan.line(&line(&head, &head), |_| {})
            .expect("a line with no change reads");
        assert_eq!(plan.admission_base(&tip), None);
        let before = format!("{plan:?}");
        std::fs::File::create_new(&flag).expect("the flag is made");
        let error = plan
            .line(&line(&head, &first), |_| {})
            .expect_err("the pushed commits cannot be listed");
        assert!(
            matches!(&error, Failure::Git(_))
                && error
                    .to_string()
                    .starts_with(&format!("git rev-list {head} --not ")),
            "{error}"
        );
        assert_eq!(format!("{plan:?}"), before);
        assert_eq!(plan.admission_base(&tip), None);
        std::fs::remove_file(&flag).expect("the flag is removed");
        plan.line(&line(&head, &first), |_| {})
            .expect("the pushed commits are listed");
        let named = plan.admission_base(&tip).map(ToString::to_string);
        assert_eq!(named, Some(base));
        return;
    }
    let (repository, base) = fixture("read-base-then-failed-last-read");
    let first = repository.commit(&[(ADMISSION, &taught())]);
    let head = repository.commit(&[("verification/obligations.json", "{}")]);
    let parent = repository
        .top
        .parent()
        .expect("the repository has a parent");
    let wrapper = fresh(parent, "wrapper-");
    let flag = wrapper.join("refuse");
    executable(
        &wrapper.join("git"),
        &crate::scratch_support::delegating(
            true,
            &format!(
                "case \"$*\" in \"rev-list {head} --not \"*) if [ -e \"$ROW_FLAG\" ]; then {REFUSED}; fi;; esac"
            ),
            "REAL_GIT",
        ),
    );
    let mut path = wrapper.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH is set"));
    repository.in_child_with(
        &repository.top,
        &id(
            module_path!(),
            "a_line_that_read_a_base_and_fails_at_its_last_read_leaves_the_plan_as_it_was",
        ),
        &[
            ("BASE", &base),
            ("FIRST", &first),
            ("HEAD", &head),
            ("FLAG", &flag.to_string_lossy()),
        ],
        &[
            ("PATH", path.as_os_str()),
            ("REAL_GIT", which("git").as_os_str()),
        ],
    );
}

#[test]
fn the_checkouts_admission_script_holds_the_quoted_option_the_tool_reads() {
    let rules = std::fs::read(top().join(ADMISSION)).expect("the checkout's argument rules read");
    assert!(
        rules.windows(8).any(|window| window == b"\"--base\""),
        "{ADMISSION} of the checkout holds no \"--base\", so the pre-push tool names no base for its \
         admission; `admission_base` of crates/kestrike-tools/src/hook/reads.rs reads that text \
         at the pushed tip"
    );
}
