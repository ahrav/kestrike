use std::process::Command;

use kestrike_tools::hook::{Failure, Plan};
use kestrike_tools::text::Text;

use super::chaos_checks::{CONTROLS, JUDGES_RAN, JUDGES_TEST, contract};
use super::lines::{fixture, line};
use super::push::{
    Fixture, Run, STUB, VERUS_PACKAGE, ZERO, executable, fresh, reconcile_line, top, which,
};
use super::repository::{child, id};
use super::sent::tracks_an_unrelated_root;

pub(super) const SCRIPT: &str = "scripts/verify-receipts.py";
const SELECTION: [&str; 1] = ["verify-receipts.py admit"];
const EVERY: [&str; 1] = ["verify-receipts.py admit"];
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const REFUSED: &str = "echo 'fatal: refused by the stand-in' >&2; exit 128";

/// The pre-push tool reads the quoted `"--base"` in this script as the sign that its `admit` takes
/// `--base`.
pub(super) fn taught() -> String {
    format!("{STUB}BASE = \"--base\"\n# argv\n")
}

pub(super) fn argv(words: &[&str]) -> Vec<String> {
    std::iter::once(words.len().to_string())
        .chain(words.iter().map(|word| (*word).to_owned()))
        .collect()
}

pub(super) fn words(base: &str) -> String {
    format!("python3 scripts/verify-receipts.py admit --base {base}")
}

pub(super) fn admitted(base: &str) -> Vec<String> {
    vec![format!("verify-receipts.py admit --base {base}")]
}

fn first_and_head(fx: &Fixture) -> (String, String) {
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(SCRIPT, &taught())]);
    let head = fx.commit(&[("verification/obligations.json", "{}")]);
    (first, head)
}

#[test]
fn admit_names_the_tips_merge_base_with_origin_main_at_a_tip_whose_script_takes_a_base() {
    let fx = Fixture::new();
    let plain = fx.commit(&[("verification/control-less.json", "{}")]);
    let run = fx.push(&[(&plain, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    let bare = fx.commit(&[(SCRIPT, &format!("{STUB}# argv\n"))]);
    fx.clear();
    let run = fx.push(&[(&bare, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    assert_eq!(fx.lines(".argv"), argv(&["admit"]));
    let (first, head) = first_and_head(&fx);
    let lacked = "2".repeat(40);
    let announced = format!("pre-push: {}: {}", &head[..12], words(&fx.base));
    for remote in [fx.base.as_str(), &first, ZERO, &lacked] {
        fx.clear();
        let run = fx.push(&[(&head, remote)]);
        assert_eq!(run.code, Some(0), "{remote}: {}", run.stderr);
        assert_eq!(fx.ran(), admitted(&fx.base), "{remote}");
        assert_eq!(
            fx.lines(".argv"),
            argv(&["admit", "--base", &fx.base]),
            "{remote}"
        );
        assert!(
            run.stderr.lines().any(|line| line == announced),
            "{remote}: {}",
            run.stderr
        );
    }
}

#[test]
fn a_failed_admission_with_a_base_is_listed_with_its_base() {
    let fx = Fixture::new();
    let (first, head) = first_and_head(&fx);
    let run = fx.push_with(&[(&head, &first)], &[("verify_receipts", 4)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    let lines: Vec<&str> = run.stderr.lines().collect();
    let announced = format!("pre-push: {}: {}", &head[..12], words(&fx.base));
    let failed = format!("pre-push: failed: {}", words(&fx.base));
    assert!(lines.contains(&announced.as_str()), "{}", run.stderr);
    assert!(lines.contains(&failed.as_str()), "{}", run.stderr);
}

#[test]
fn the_admission_names_the_merge_base_with_origin_main_where_it_stands() {
    let fx = Fixture::new();
    let ahead = fx.commit(&[("crates/plain.rs", "ahead\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &ahead]);
    let (first, head) = first_and_head(&fx);
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.git(&["merge", "-q", "--no-edit", &ahead]);
    let merged = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&merged, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new());
    let tip = fx.commit(&[("verification/intake/a-row.json", "{}")]);
    fx.clear();
    let run = fx.push(&[(&tip, &merged)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&ahead));
    fx.clear();
    let run = fx.push(&[(&merged, &head), (&merged, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&ahead));
    fx.clear();
    let run = fx.push(&[(&head, &first), (&tip, &merged)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [admitted(&fx.base), admitted(&ahead)].concat());
    assert_eq!(
        fx.lines(".argv"),
        [
            argv(&["admit", "--base", &fx.base]),
            argv(&["admit", "--base", &ahead])
        ]
        .concat()
    );
    fx.clear();
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), tip);
    let run = fx.push(&[(&head, &first)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
}

#[test]
fn admit_names_no_base_without_origin_main_a_shared_history_or_a_script_that_takes_one() {
    let fx = Fixture::new();
    let untaught = fx.commit(&[("verification/obligations.json", "{}")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let single = fx.commit(&[(SCRIPT, &format!("{STUB}BASE = '--base'\n"))]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let first = fx.commit(&[(SCRIPT, &taught())]);
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), first);
    let run = fx.push(&[(&untaught, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.clear();
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), first);
    let run = fx.push(&[(&single, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    let root = fx.git(&["commit-tree", EMPTY_TREE, "-m", "an unrelated root"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &root]);
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    fx.clear();
    let run = fx.push(&[(&first, &untaught)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), SELECTION);
    fx.clear();
    let run = fx.push(&[(&first, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), EVERY);
    assert!(run.reconciled(&first), "{}", run.stderr);
}

#[test]
fn admit_with_a_base_keeps_its_place_between_selection_and_reconciliation() {
    let fx = Fixture::new();
    let head = fx.commit(&[(SCRIPT, &taught()), (VERUS_PACKAGE, "// edited\n")]);
    let every = admitted(&fx.base);
    let ordered = |run: &Run| {
        let admit = run
            .stderr
            .find(&format!("pre-push: {}: {}", &head[..12], words(&fx.base)));
        let reconcile = run.stderr.find(&reconcile_line(&head));
        admit.is_some() && admit < reconcile
    };
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), every);
    assert!(ordered(&run), "{}", run.stderr);
    fx.clear();
    let run = fx.push(&[(&head, &fx.base), (&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), every);
    assert!(ordered(&run), "{}", run.stderr);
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
        let fx = Fixture::new();
        let t = fx.commit(&[(SCRIPT, &taught())]);
        let child = fx.commit(&[("notes.txt", "n\n")]);
        let run = fx.push(&[(&t, &fx.base)]);
        assert_eq!(run.code, Some(0), "{failed:?}: {}", run.stderr);
        assert_eq!(fx.ran(), admitted(&fx.base), "{failed:?}");
        fx.clear();
        let expected = if let Some(refused) = refused {
            fx.wrap_git_around(&format!(
                "case \" $* \" in *' {refused} '*) {REFUSED};; esac"
            ));
            format!("pre-push: {failed}fatal: refused by the stand-in")
        } else {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            fx.git(&["update-ref", "refs/remotes/origin/main/child", &fx.base]);
            format!("pre-push: {failed}{t}: ")
        };
        let run = fx.push(&[(&t, &fx.base)]);
        assert_eq!(run.code, Some(2), "{failed:?}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        assert!(last.starts_with(&expected), "{failed:?}: {}", run.stderr);
        assert_eq!(fx.ran(), Vec::<String>::new(), "{failed:?}");
        let run = fx.push(&[(&child, &t)]);
        assert_eq!(run.code, Some(0), "{failed:?}: {}", run.stderr);
        assert_eq!(fx.ran(), Vec::<String>::new(), "{failed:?}");
    }
    let fx = Fixture::new();
    let t = fx.commit(&[(SCRIPT, &taught())]);
    let read = fx.logged(".batch");
    fx.wrap_git_around(&format!(
        "case \" $* \" in *' cat-file --batch '*) if [ -e \"$STUB_LOG.batch\" ]; then {REFUSED}; fi; : > \"$STUB_LOG.batch\";; esac"
    ));
    let run = fx.push(&[(&t, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), admitted(&fx.base));
    fx.clear();
    std::fs::remove_file(&read).expect("the first batch read left its mark");
    let run = fx.push(&[(&t, &fx.base), (&t, ZERO)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run.stderr.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("pre-push: git cat-file --batch: fatal: refused by the stand-in"),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
}

#[test]
fn only_an_admitting_line_at_a_tip_whose_script_takes_a_base_reads_origin_main() {
    let fx = Fixture::new();
    let untaught = fx.commit(&[("verification/obligations.json", "{}")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let t = fx.commit(&[(SCRIPT, &taught())]);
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
        assert_eq!(run.code, Some(0), "{pairs:?}: {}", run.stderr);
        let expected = if read.is_some() {
            admitted(&fx.base)
        } else {
            SELECTION.map(str::to_owned).to_vec()
        };
        assert_eq!(fx.ran(), expected, "{pairs:?}");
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
    let first = repository.commit(&[(SCRIPT, &taught())]);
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
    let first = repository.commit(&[(SCRIPT, &taught())]);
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
    let script = std::fs::read(top().join(SCRIPT)).expect("the checkout's admission script reads");
    assert!(
        script.windows(8).any(|window| window == b"\"--base\""),
        "{SCRIPT} of the checkout holds no \"--base\", so the pre-push tool names no base for its \
         admission; the row of crates/kestrike-tools/src/hook/reads.rs in the table Rules held twice \
         of docs/agents/tools.md pairs the two files"
    );
}

#[test]
fn the_admission_alone_gets_the_hook_s_running_image() {
    let fx = Fixture::new();
    let image = |fx: &Fixture| {
        let env =
            std::fs::read_to_string(fx.logged(".env")).expect("the check logs its environment");
        env.lines()
            .filter_map(|line| line.strip_prefix(&format!("{}=", kestrike_tools::hook::IMAGE)))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let admitting = fx.commit(&[(SCRIPT, &format!("# env\n{STUB}"))]);
    let run = fx.push(&[(&admitting, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let named = image(&fx);
    assert_eq!(named.len(), 1, "{named:?}");
    let pid = named[0]
        .strip_prefix("/proc/")
        .and_then(|rest| rest.strip_suffix("/exe"))
        .unwrap_or_else(|| panic!("{named:?}"));
    assert!(pid.parse::<u32>().is_ok_and(|pid| pid > 1), "{named:?}");

    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    contract(&fx);
    let judged = fx.commit(&[(JUDGES_TEST, &format!("# env\n{STUB}"))]);
    let calibrated = fx.commit(&[(CONTROLS, "depth, n and k\n")]);
    let run = fx.push(&[(&calibrated, &judged)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [JUDGES_RAN]);
    assert_eq!(image(&fx), Vec::<String>::new());
}
