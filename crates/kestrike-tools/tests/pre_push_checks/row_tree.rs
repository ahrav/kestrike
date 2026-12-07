//! Successive pushes that hold the row lock use the same worktree path. If that path is taken or
//! the tool cannot show that using it is safe, the push runs its checks at a generated path.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use kestrike_tools::text::Text;

use super::chaos_checks::HOST_STOP_CASES;
use super::push::{
    Fixture, Run, Tool, directory, finished, fresh, scratch_root, signal, signal_tool,
    spawn_with_input, waited,
};
use super::row_place::{INPUT, ROW_TREE, entries, own, row, row_tree_at, set_mode, volumes};

/// The stand-in `cargo` runs this text in the worktree. It logs the commit of `HEAD`, whether
/// `HEAD` is detached, Git's status for changed tracked entries and for untracked and ignored
/// entries, and the row's input. It then leaves an untracked file in a new directory, a file in a
/// tracked directory, which the first case's tips ignore, and a changed tracked file, and logs a
/// line where one of these writes fails.
const PROBE: &str = "{ git rev-parse HEAD; git symbolic-ref -q HEAD; echo \"symbolic-ref $?\"; \
                     git status --porcelain --ignored --untracked-files=all; \
                     cat scripts/host-stop-fixtures/operator.json; } >> \"$STUB_LOG.tree\" 2>&1; \
                     { mkdir new && : > new/untracked && : > crates/kestrike-tools/tests/ignored \
                     && echo edited >> crates/plain.rs; } \
                     || echo 'a write of the probe failed' >> \"$STUB_LOG.tree\"";

/// The lines [`PROBE`] logs in a new worktree of `tip` whose input holds `input`: the tool's copy of
/// the checkout's `Cargo.lock` is the one entry Git's status names.
fn seen<'a>(tip: &'a str, input: &'a str) -> [&'a str; 4] {
    [tip, "symbolic-ref 1", "?? Cargo.lock", input]
}

const DRAWN: &str = "so this tip's checks run in a worktree of a drawn name, where a Cargo row \
                     compiles the tools crate whole";

pub(super) fn row_tree(fx: &Fixture) -> PathBuf {
    row_tree_at(&fx.top)
}

/// The line of a push of `head` that found `tree` taken or listed. The command names the path as one
/// word of a POSIX shell.
pub(super) fn left_line(tree: &Path, head: &str) -> String {
    let word = kestrike_tools::shell::join([&Text::from_os(tree.as_os_str())]);
    format!(
        "pre-push: {}: the worktree path {} is taken, or Git lists a worktree there, {DRAWN}; with \
         no push of this checkout running and no process of an earlier push left, git worktree \
         remove --force --force -- {word} frees the path, and where Git answers that it cannot, \
         delete that directory and, where Git still lists the path, run the command again",
        &head[..12],
        tree.display()
    )
}

/// `tree` names the worktree where the stand-in `cargo` ran. `drawn` checks that the worktree sat in
/// the row worktree's parent directory under a generated name distinct from the row's, and that the
/// path no longer exists.
pub(super) fn drawn(tree: &str, top: &Path) {
    let tree = Path::new(tree);
    assert_eq!(tree.parent(), row_tree_at(top).parent());
    let name = tree.file_name().expect("the worktree has a name");
    let name = name.to_string_lossy();
    assert!(name.starts_with("kestrike-pre-push-"), "{name}");
    assert_eq!(name.len(), "kestrike-pre-push-".len() + 8, "{name}");
    assert!(!tree.exists(), "{name} is removed");
}

pub(super) fn said(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter(|line| line.contains("worktree of a drawn name"))
        .collect()
}

fn drew(fx: &Fixture, top: &Path, run: &Run, line: &str) {
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(said(&run.stderr), [line]);
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    drawn(&dirs[0], top);
}

fn at_row(fx: &Fixture, run: &Run) {
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(said(&run.stderr), Vec::<&str>::new());
    assert_eq!(fx.cargo_dirs(), [row_tree(fx).display().to_string()]);
}

fn state(path: &Path) -> (i64, i64, u64) {
    let found = fs::symlink_metadata(path).expect("the entry reads");
    (found.mtime(), found.mtime_nsec(), found.ino())
}

#[test]
fn two_pushes_one_behind_the_other_run_the_row_at_one_path_each_on_its_own_tip_s_files() {
    let mut fx = Fixture::new();
    fx.set("STUB_IN_TREE", PROBE);
    let held = fx.commit(&[
        (HOST_STOP_CASES, ""),
        (".gitignore", "ignored\n"),
        ("gone", "\n"),
    ]);
    let first = fx.commit(&[(INPUT, "{\"tip\": 1}\n")]);
    fx.git(&["rm", "-q", "gone"]);
    let second = fx.commit(&[(INPUT, "{\"tip\": 2}\n")]);
    for (tip, base) in [(&first, &held), (&second, &first)] {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(said(&run.stderr), Vec::<&str>::new());
    }
    let tree = row_tree(&fx).display().to_string();
    assert_eq!(fx.cargo_dirs(), [tree.clone(), tree]);
    let expected = [seen(&first, "{\"tip\": 1}"), seen(&second, "{\"tip\": 2}")].concat();
    assert_eq!(fx.lines(".tree"), expected);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

fn push_at(fx: &Fixture, top: &Path, head: &str, held: &str) -> Run {
    let mut command = fx.tool_at(top);
    command.current_dir(&fx.repo);
    finished(spawn_with_input(
        &mut command,
        Fixture::input(&[(head, held)]),
    ))
}

#[test]
fn a_directory_at_the_row_s_name_that_a_process_stands_in_is_left_as_it_is() {
    let mut fx = Fixture::new();
    fx.set("STUB_IN_TREE", PROBE);
    let (held, head) = row(&fx);
    let top = fx.temp.join("a top's");
    directory(&top.join("target/tools"), 0o755);
    directory(&top.join("target/pre-push.d"), 0o700);
    set_mode(&top, 0o700);
    fs::write(top.join("Cargo.lock"), "version = 4\n").expect("the lock is written");
    let left = row_tree_at(&top);
    directory(&left, 0o700);
    fs::write(left.join("held"), "held\n").expect("the file is written");
    let before = state(&left);
    let holder = Command::new("/bin/sh")
        .args(["-c", "read line; cat ./held"])
        .current_dir(&left)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the holder starts");
    let holder = Tool::from(holder);
    let run = push_at(&fx, &top, &head, &held);
    let line = left_line(&left, &head);
    let word = line
        .split_once("--force --force -- ")
        .and_then(|(_, rest)| rest.split_once(" frees the path"))
        .map(|(word, _)| Text::from(word))
        .expect("the line holds the command");
    assert_eq!(
        kestrike_tools::shell::split(&word).expect("the word splits"),
        [Text::from_os(left.as_os_str())]
    );
    assert_ne!(word.to_string(), left.display().to_string());
    drew(&fx, &top, &run, &line);
    assert_eq!(fx.lines(".tree"), seen(&head, "{}"));
    assert_eq!(
        entries(left.parent().expect("the tree has a parent")),
        [ROW_TREE]
    );
    assert_eq!(entries(&left), ["held"]);
    assert_eq!(state(&left), before);
    let held = finished(holder);
    assert_eq!((held.code, held.stdout.as_str()), (Some(0), "held\n"));
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn an_empty_directory_or_another_entry_at_the_row_s_name_stays_and_the_push_draws_a_name() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    at_row(&fx, &fx.push(&[(&head, &held)]));
    let left = row_tree(&fx);
    directory(&left, 0o700);
    let open = File::open(&left).expect("the directory opens");
    let before = state(&left);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    drew(&fx, &fx.top, &run, &left_line(&left, &head));
    assert_eq!(entries(&left), Vec::<String>::new());
    assert_eq!(state(&left), before);
    drop(open);
    fs::remove_dir(&left).expect("the directory is removed");
    let entry = format!(
        "pre-push: {}: the worktree path {} holds an entry that is no directory, {DRAWN}; with no \
         push of this checkout running, remove that entry",
        &head[..12],
        left.display()
    );
    for link in [false, true] {
        if link {
            symlink(fx.temp.join("elsewhere"), &left).expect("the link is made");
        } else {
            fs::write(&left, "kept\n").expect("the file is written");
        }
        let before = state(&left);
        fx.clear();
        let run = fx.push(&[(&head, &held)]);
        drew(&fx, &fx.top, &run, &entry);
        assert_eq!(state(&left), before, "{link}");
        assert!(!fx.temp.join("elsewhere").exists());
        fs::remove_file(&left).expect("the entry is removed");
    }
    fx.clear();
    at_row(&fx, &fx.push(&[(&head, &held)]));
}

#[test]
fn a_worktree_that_git_lists_at_the_row_s_path_under_another_spelling_stays_listed() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    at_row(&fx, &fx.push(&[(&head, &held)]));
    let spelled = own(&fx).join(ROW_TREE);
    let path = spelled.to_str().expect("the scratch path is UTF-8");
    let (_, private) = volumes(&fx);
    let moved = private.join("moved");
    for linked in [false, true] {
        if linked {
            fx.git(&["worktree", "remove", "--force", "--force", "--", path]);
        }
        fx.git(&["worktree", "add", "-q", "--detach", path, &held]);
        fs::remove_dir_all(&spelled).expect("the worktree's directory is removed");
        if !linked {
            fs::rename(fx.top.join("target"), &moved).expect("the target is moved");
            symlink(&moved, fx.top.join("target")).expect("the link is made");
        }
        let tree = row_tree(&fx);
        assert_ne!(tree, spelled);
        fx.clear();
        let run = fx.push(&[(&head, &held)]);
        drew(&fx, &fx.top, &run, &left_line(&tree, &head));
        assert_eq!(entries(&own(&fx)), Vec::<String>::new());
        assert_eq!(fx.worktrees(), 2, "Git still lists the worktree");
    }
    fx.git(&["worktree", "remove", "--force", "--force", "--", path]);
    fx.clear();
    at_row(&fx, &fx.push(&[(&head, &held)]));
}

const LISTING: &str = "[ \"$1 $2 $4\" = 'worktree list -z' ]";

#[test]
fn a_listing_that_git_refuses_gives_the_tip_a_drawn_name_and_claims_nothing() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    fx.wrap_git_around(&format!(
        "if {LISTING}; then echo 'usage: git worktree list' >&2; exit 129; fi"
    ));
    let run = fx.push(&[(&head, &held)]);
    let line = format!(
        "pre-push: {}: Git did not list its worktrees (git worktree list --porcelain -z: usage: \
         git worktree list), {DRAWN}",
        &head[..12]
    );
    drew(&fx, &fx.top, &run, &line);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_signal_while_git_lists_its_worktrees_stops_the_listing_and_makes_no_worktree() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = worktree ]; then printf '%s\\n' \"$2\" >> \"$STUB_LOG.git\"; fi\n\
         if {LISTING}; then {}; fi",
        signal_tool()
    ));
    let tool = fx.start(&Fixture::input(&[(&head, &held)]));
    assert!(
        waited(|| fx.logged(".reached").exists()),
        "the listing starts"
    );
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(fx.lines(".git"), ["list"]);
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    fs::remove_file(fx.bin.join("git")).expect("the wrapper is removed");
    fx.clear();
    at_row(&fx, &fx.push(&[(&head, &held)]));
}

#[test]
fn a_worktree_with_a_file_no_newer_than_a_build_entry_gives_the_tip_a_drawn_name() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    at_row(&fx, &fx.push(&[(&head, &held)]));
    let unit = fx.top.join("target/tools/debug/unit");
    directory(unit.parent().expect("the entry has a parent"), 0o755);
    let hour = Duration::from_secs(3600);
    let set = |time: SystemTime| {
        File::create(&unit)
            .and_then(|file| file.set_modified(time))
            .expect("the entry's time is set");
        File::open(unit.parent().expect("the entry has a parent"))
            .and_then(|directory| directory.set_modified(time - hour))
            .expect("the directory's time is set");
    };
    let line = |oldest: &str| {
        format!(
            "{oldest}, the oldest entry of the new worktree, does not read as newer than {}, the \
             newest entry of the build directory, {DRAWN}",
            unit.display()
        )
    };
    set(SystemTime::now() + hour);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    let lines = said(&run.stderr);
    assert_eq!(lines.len(), 1, "{}", run.stderr);
    let within = format!("pre-push: {}: {}/", &head[..12], row_tree(&fx).display());
    assert!(
        lines[0].starts_with(&within) && lines[0].ends_with(&line("")),
        "{}",
        run.stderr
    );
    drew(&fx, &fx.top, &run, lines[0]);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    set(SystemTime::now() - hour);
    fx.clear();
    at_row(&fx, &fx.push(&[(&head, &held)]));
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree add' ]; then \"${0%/*}/../delegate/git\" \"$@\" || exit; \
         touch -d '2 hours ago' \"$5/crates/plain.rs\"; exit; fi",
    );
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    let oldest = format!(
        "pre-push: {}: {}",
        &head[..12],
        row_tree(&fx).join("crates/plain.rs").display()
    );
    drew(&fx, &fx.top, &run, &line(&oldest));
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

#[test]
fn a_line_on_a_drawn_name_that_cannot_be_written_ends_the_push_with_120_and_adds_no_worktree() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    at_row(&fx, &fx.push(&[(&head, &held)]));
    directory(&row_tree(&fx), 0o700);
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = worktree ]; then printf '%s\\n' \"$2\" >> \"$STUB_LOG.git\"; fi\n\
         if {LISTING}; then {}; fi",
        signal_tool()
    ));
    fx.clear();
    let mut command = fx.tool();
    let mut child = command
        .current_dir(&fx.repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let tool_input = Fixture::input(&[(&head, &held)]);
    let mut stdin = child.stdin.take().expect("standard input is piped");
    stdin
        .write_all(tool_input.as_bytes())
        .expect("the ref lines are written");
    drop(stdin);
    let errors = child.stderr.take();
    let tool = Tool::from(child);
    assert!(
        waited(|| fx.logged(".reached").exists()),
        "the listing starts behind the push's first line"
    );
    drop(errors);
    fs::write(fx.logged(".signalled"), "").expect("the listing is let go on");
    let run = finished(tool);
    assert_eq!(run.code, Some(120), "{}", run.stderr);
    assert_eq!(fx.lines(".git"), ["list"]);
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(entries(&own(&fx)), [ROW_TREE]);
    assert_eq!(fx.worktrees(), 1);
}

#[test]
fn a_row_path_that_cannot_be_made_ends_the_push_with_exit_1_and_its_path() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    at_row(&fx, &fx.push(&[(&head, &held)]));
    // SAFETY: `geteuid` takes no argument and touches no memory of the caller.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    set_mode(&own(&fx), 0o500);
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    set_mode(&own(&fx), 0o700);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let line = format!(
        "pre-push-checks: {}: Permission denied (os error 13)",
        row_tree(&fx).display()
    );
    assert_eq!(run.stderr.lines().last(), Some(line.as_str()));
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

/// The tool keeps the row's path only where every file of the worktree is newer than every build
/// entry, since Cargo calls a unit fresh while each source it lists is at or before the unit's
/// recorded time, whatever the source's bytes are. This case holds that rule of the Cargo that runs
/// the test: a changed source with its earlier time is fresh, and the same source with a new time
/// is built again.
#[test]
fn cargo_calls_a_unit_fresh_whose_changed_source_keeps_its_earlier_time() {
    let cargo = std::env::var_os("CARGO").expect("Cargo names itself to a test");
    let root = fresh(scratch_root(), "cargo-times-");
    directory(&root.join("src"), 0o755);
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"times\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("the manifest is written");
    let source = root.join("src/lib.rs");
    let built = || {
        let child = Command::new(&cargo)
            .args(["build", "--offline", "--verbose"])
            .current_dir(&root)
            .env("CARGO_TARGET_DIR", root.join("target"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("cargo starts");
        let run = finished(Tool::from(child));
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        run.stderr
    };
    fs::write(&source, "pub fn one() -> u32 { 1 }\n").expect("the source is written");
    let first = built();
    assert!(first.contains("Compiling times v0.1.0"), "{first}");
    let earlier = fs::metadata(&source)
        .and_then(|found| found.modified())
        .expect("the source's time reads");
    fs::write(&source, "pub fn one() -> u32 { 2 }\n").expect("the source is changed");
    let changed = File::options()
        .write(true)
        .open(&source)
        .expect("the source opens");
    changed
        .set_modified(earlier)
        .expect("the source's time is set back");
    let second = built();
    assert!(second.contains("Fresh times v0.1.0"), "{second}");
    changed
        .set_modified(SystemTime::now() + Duration::from_secs(60))
        .expect("the source's time is set ahead");
    let third = built();
    assert!(third.contains("Compiling times v0.1.0"), "{third}");
    fs::remove_dir_all(&root).expect("the package is removed");
}
