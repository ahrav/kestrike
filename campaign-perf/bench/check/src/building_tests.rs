use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use crate::building::{
    CHECK_NAME, LINE_LIMIT, LINK, Link, NAMES, NATIVE, OUT, RECIPE_LIMIT, Rename, Said, Staged,
    TURN, artifact, bounded, built, built_by, finish_by, lines, measure_words, passed, refused,
    regulars, sync_directory, withdraw,
};
use crate::custody::Lock;
use crate::custody_tests::Scratch;
use crate::system_tests::gone;

/// A run that ends by its deadline has this long ahead of it, and a shell writes its process id well inside it.
const LAPSE: Duration = Duration::from_secs(4);

fn fifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.expect("mkfifo starts").success());
}

fn inside<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(call()));
    let ended = receiver.recv_timeout(Duration::from_secs(10));
    ended.expect("the call ends with no writer")
}

#[test]
fn a_recipe_that_is_no_regular_file_or_passes_its_limit_is_refused_by_its_name() {
    let scratch = Scratch::new("recipe-kind");
    fifo(&scratch.0.join("fifo.md"));
    let top = scratch.0.clone();
    let refusal = inside(move || measure_words(&top, Path::new("fifo.md")));
    let wanted = "fifo.md: it is no regular file".to_owned();
    assert_eq!(refusal, Err(wanted));
    let line = crate::recipe::command();
    let mut text = format!("{}\n```bash\n{line}\n```\n", crate::recipe::SECTION);
    let limit = usize::try_from(RECIPE_LIMIT).expect("the limit fits");
    text.push_str(&" ".repeat(limit - text.len()));
    let path = scratch.0.join("long.md");
    fs::write(&path, &text).expect("written");
    let words = measure_words(&scratch.0, Path::new("long.md"));
    assert_eq!(words, Ok(&crate::recipe::ARGUMENTS[..]));
    text.push(' ');
    fs::write(&path, &text).expect("written");
    let refusal = measure_words(&scratch.0, Path::new("long.md"));
    assert_eq!(refusal, Err("long.md: it passes 1048576 bytes".to_owned()));
    fs::write(&path, b"\xff\n").expect("written");
    let refusal = measure_words(&scratch.0, Path::new("long.md"));
    assert_eq!(refusal, Err("long.md: it is not UTF-8".to_owned()));
}

#[test]
fn an_absent_recipe_is_refused_by_its_name() {
    let scratch = Scratch::new("absent");
    let refusal = measure_words(&scratch.0, Path::new("absent.md")).expect_err("refused");
    assert!(
        refusal.starts_with("absent.md: it cannot be read"),
        "{refusal}"
    );
}

#[test]
fn the_block_s_refused_names_are_refused_and_the_dev_profile_values_pass() {
    for name in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
        "CARGO_PROFILE_RELEASE_DEBUG",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
        "CARGO_INCREMENTAL",
        "CARGO_BUILD_INCREMENTAL",
        "CARGO_BUILD_TARGET",
        "CARGO_RESOLVER_LOCKFILE_PATH",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    ] {
        assert!(refused(name), "{name}");
    }
    for name in [
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CARGO_PROFILE_DEV_DEBUG",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "CARGO_TARGET_DIR",
    ] {
        assert!(!refused(name), "{name}");
    }
}

#[test]
fn the_recipe_block_s_refused_names_are_refused_here() {
    let path = crate::custody_tests::repository()
        .join("crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md");
    let text = fs::read_to_string(path).expect("the recipe reads");
    let (_, section) = text
        .split_once(&format!("\n{}\n", crate::recipe::SECTION))
        .expect("the recipe holds its section");
    let listed = section
        .lines()
        .find_map(|line| line.trim().strip_prefix("for name in RUSTFLAGS"))
        .and_then(|rest| rest.split_once("; do"))
        .map(|(rest, _)| format!("RUSTFLAGS{rest}"))
        .expect("the section lists the refused flag variables");
    let patterns = section
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("CARGO_PROFILE_* |") && line.ends_with(')'))
        .expect("the section holds the refused patterns");
    let mut names: Vec<String> = listed.split_whitespace().map(str::to_owned).collect();
    for pattern in patterns.trim_end_matches(')').split('|').map(str::trim) {
        names.push(pattern.replace('*', "AARCH64_UNKNOWN_LINUX_GNU"));
        names.push(pattern.replace('*', "X"));
    }
    assert!(names.len() >= 3 + 2 * 6, "{names:?}");
    for name in names {
        assert!(refused(&name), "{name}");
    }
}

#[test]
fn one_passing_line_of_the_file_s_own_digest_alone_admits_the_measure() {
    let digest = "0123456789abcdef".repeat(4);
    let line = format!("{digest}  passed\n");
    assert!(passed(true, &line, &digest));
    assert!(!passed(false, &line, &digest));
    for said in [
        String::new(),
        "passed\n".to_owned(),
        format!("{digest}  passed"),
        format!("{digest} passed\n"),
        format!("{line}{line}"),
        format!("{line}measure-symbols: a line behind the verdict\n"),
        format!("{digest}  refused x: a test module\n{line}"),
        format!("{}  passed\n", &digest[1..]),
        format!("{digest}0  passed\n"),
        format!("{}  passed\n", digest.to_uppercase()),
        format!("{}  passed\n", "fedcba9876543210".repeat(4)),
    ] {
        assert!(!passed(true, &said, &digest), "{said:?}");
    }
}

fn link_in(scratch: &Scratch) -> String {
    scratch.0.join("link").to_str().expect("UTF-8").to_owned()
}

#[test]
fn the_link_points_at_the_resolved_checkout_and_holds_its_lock() {
    let scratch = Scratch::new("link");
    let top = scratch.0.join("top");
    fs::create_dir(&top).expect("the checkout is made");
    let path = link_in(&scratch);
    let held = Link::point(&path, &top, Duration::from_secs(1)).expect("the link is pointed");
    let resolved = fs::canonicalize(&top).expect("the checkout resolves");
    assert_eq!(fs::read_link(&path).expect("the link reads"), resolved);
    let second = fs::File::options()
        .write(true)
        .open(format!("{path}.lock"))
        .expect("opens");
    assert!(matches!(
        second.try_lock(),
        Err(fs::TryLockError::WouldBlock)
    ));
    let waited = Link::point(&path, &top, Duration::from_millis(300));
    assert!(waited.is_err_and(|refusal| refusal.contains("another holder held")));
    drop(held);
    let again =
        Link::point(&path, &top, Duration::from_secs(1)).expect("the link is pointed again");
    assert_eq!(
        fs::read_link(&again.path).expect("the link reads"),
        resolved
    );
    assert!(!scratch.0.join("link.staged").exists());
}

#[test]
fn a_link_path_of_another_form_or_kind_is_refused_and_left_as_it_stands() {
    let scratch = Scratch::new("refused");
    let top = scratch.0.clone();
    for path in ["relative/link", "/a//b", "/a/./b", "/a/../b", "/a/b/"] {
        let refusal = Link::point(path, &top, Duration::from_secs(1))
            .err()
            .expect("refused");
        assert!(
            refusal.contains("no absolute path in normal form"),
            "{path}: {refusal}"
        );
    }
    let path = link_in(&scratch);
    fs::write(&path, b"kept").expect("a file stands at the link");
    let refusal = Link::point(&path, &top, Duration::from_secs(1))
        .err()
        .expect("refused");
    assert!(refusal.contains("an entry other than a link"), "{refusal}");
    assert_eq!(fs::read(&path).expect("the file reads"), b"kept");
    let other = scratch.0.join("other");
    fs::write(&other, b"").expect("another file stands");
    let linked = scratch.0.join("linked");
    std::os::unix::fs::symlink(&other, format!("{}.lock", linked.display()))
        .expect("a linked lock");
    let linked = linked.to_str().expect("UTF-8");
    let refusal = Link::point(linked, &top, Duration::from_secs(1))
        .err()
        .expect("refused");
    assert!(refusal.contains("no regular file"), "{refusal}");
}

#[test]
fn a_held_link_keeps_its_checkout_and_a_later_build_repoints_it() {
    let scratch = Scratch::new("repoint");
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    fs::create_dir(&first).expect("made");
    fs::create_dir(&second).expect("made");
    let path = link_in(&scratch);
    let held = Link::point(&path, &first, Duration::ZERO).expect("pointed");
    let resolved = |top: &Path| fs::canonicalize(top).expect("resolves");
    let waited = Link::point(&path, &second, Duration::ZERO);
    assert!(waited.is_err_and(|refusal| refusal.contains("another holder held")));
    assert_eq!(fs::read_link(&path).expect("reads"), resolved(&first));
    assert_eq!(held.unmoved(), Ok(()));
    drop(held);
    let staged = format!("{path}.staged");
    fs::write(&staged, b"stale").expect("a stale staged name stands");
    let again = Link::point(&path, &second, Duration::from_secs(5)).expect("pointed again");
    assert_eq!(fs::read_link(&path).expect("reads"), resolved(&second));
    assert!(fs::symlink_metadata(&staged).is_err());
    fs::remove_file(&path).expect("removed");
    std::os::unix::fs::symlink(resolved(&first), &path).expect("repointed by another");
    assert!(again.unmoved().is_err());
    drop(again);
    let kept = Link::point(&path, &second, Duration::from_secs(5)).expect("pointed");
    assert_eq!(kept.unmoved(), Ok(()));
    let lock = format!("{path}.lock");
    fs::remove_file(&lock).expect("removed");
    fs::write(&lock, b"").expect("the lock's name is made again by another");
    let refusal = kept
        .unmoved()
        .expect_err("the lock held is no longer the one named");
    assert!(refusal.contains("names another file"), "{refusal}");
}

#[test]
fn nothing_is_published_behind_a_moved_link_and_a_failed_publication_withdraws_the_rest() {
    let scratch = Scratch::new("unpublished");
    let (top, other) = (scratch.0.join("top"), scratch.0.join("other"));
    fs::create_dir(&top).expect("made");
    fs::create_dir(&other).expect("made");
    let out = scratch.0.join("out");
    fs::create_dir(&out).expect("made");
    let built = scratch.0.join("built");
    fs::write(&built, b"bytes").expect("written");
    let path = link_in(&scratch);
    let held = Link::point(&path, &top, Duration::ZERO).expect("pointed");
    let staged = |names: &[&str]| -> Vec<Staged> {
        (names.iter())
            .map(|name| Staged::copy(&built, &out, name).expect("staged"))
            .collect()
    };
    fs::create_dir(out.join("kestrike-tools")).expect("a directory at a published name");
    let refusal = finish(&out, staged(&["measure", "kestrike-tools"]), &held, || {
        Ok(None)
    })
    .expect_err("the second publication fails");
    assert!(refusal.contains("cannot be published"), "{refusal}");
    assert!(!out.join("measure").exists());
    fs::remove_dir(out.join("kestrike-tools")).expect("removed");
    fs::remove_file(&path).expect("removed");
    std::os::unix::fs::symlink(&other, &path).expect("repointed by another");
    let refusal = finish(&out, staged(&["measure"]), &held, || Ok(None))
        .expect_err("the link names another checkout");
    assert!(refusal.contains("names another entry"), "{refusal}");
    assert!(!out.join("measure").exists());
}

#[test]
fn a_measure_changed_at_its_rename_or_behind_a_failed_sync_is_withdrawn() {
    let scratch = Scratch::new("withdrawn");
    let (top, out) = (scratch.0.join("top"), scratch.0.join("out"));
    fs::create_dir(&top).expect("made");
    fs::create_dir(&out).expect("made");
    let built = scratch.0.join("built");
    fs::write(&built, b"bytes").expect("written");
    let held = Link::point(&link_in(&scratch), &top, Duration::ZERO).expect("pointed");
    let copied = |name: &str| Staged::copy(&built, &out, name).expect("staged");
    let vetted = || {
        let mut measure = copied("measure");
        measure.vetted = Some(measure.digest().expect("a digest"));
        measure
    };
    let undriven = || -> Result<Option<Staged>, String> { panic!("the driver step runs") };
    let replaced = |from: &Path, to: &Path| {
        fs::rename(from, to)?;
        fs::copy(to, to.with_extension("new"))?;
        fs::rename(to.with_extension("new"), to)
    };
    let written = |from: &Path, to: &Path| {
        fs::rename(from, to)?;
        fs::write(to, b"other")
    };
    let changes: [(Rename, &str); 2] = [
        (replaced, "/measure is another file than the staged one"),
        (
            written,
            "/measure holds other bytes than measure-symbols passed",
        ),
    ];
    for (rename, wanted) in changes {
        let mut measure = vetted();
        measure.rename = rename;
        let staged = vec![copied("kestrike-tools"), measure];
        let refusal = finish(&out, staged, &held, undriven).expect_err("refused");
        assert!(refusal.ends_with(wanted), "{refusal}");
        assert!(NAMES.iter().all(|name| !out.join(name).exists()));
    }
    let mut tools = copied("kestrike-tools");
    tools.rename = replaced;
    let refusal = finish(&out, vec![vetted(), tools], &held, undriven).expect_err("refused");
    let wanted = "/kestrike-tools is another file than the staged one";
    assert!(refusal.ends_with(wanted), "{refusal}");
    let mut tools = copied("kestrike-tools");
    fs::remove_file(&tools.path).expect("removed");
    fs::write(&tools.path, b"bytes").expect("another file at the staging name");
    tools.rename = |_, _| panic!("the rename runs");
    let refusal = finish(&out, vec![tools], &held, undriven).expect_err("refused");
    let wanted = "/.kestrike-tools.staged is another file than the staged one";
    assert!(refusal.ends_with(wanted), "{refusal}");
    assert_eq!(standing(&out), NONE);
    let core = || vec![vetted(), copied("kestrike-tools"), copied("check")];
    let syncs = Syncs::failing(&out, 0);
    let refusal = finish_by(&out, core(), &held, undriven, |path| syncs.sync(path));
    let both = "no sync 1; the withdrawal behind it failed: no sync 2";
    assert_eq!(refusal, Err(both.to_owned()));
    assert_eq!(standing(&out), NONE);
    let seen = [CORE, NONE].map(|names| (out.clone(), names));
    assert_eq!(*syncs.seen.borrow(), seen);
    let syncs = Syncs::failing(&out, 1);
    let driven = || Ok(Some(copied("driver")));
    let refusal = finish_by(&out, core(), &held, driven, |path| syncs.sync(path));
    let both = "no sync 2; the withdrawal behind it failed: no sync 3";
    assert_eq!(refusal, Err(both.to_owned()));
    assert_eq!(standing(&out), CORE);
    let seen = [CORE, [true; 4], CORE].map(|names| (out.clone(), names));
    assert_eq!(*syncs.seen.borrow(), seen);
    fs::create_dir(out.join("driver")).expect("a directory at the driver's name");
    let driven = || Ok(Some(copied("driver")));
    let refusal = finish(&out, core(), &held, driven).expect_err("refused");
    let (first, left) = refusal
        .split_once("; the withdrawal behind it failed: ")
        .expect("both faults");
    assert!(first.contains("/driver cannot be published"), "{first}");
    assert!(left.ends_with("/driver is a directory"), "{left}");
    fs::remove_dir(out.join("driver")).expect("removed");
    assert_eq!(standing(&out), CORE);
    let changed = || {
        let mut driver = copied("driver");
        driver.rename = replaced;
        Ok(Some(driver))
    };
    let refusal = finish(&out, core(), &held, changed).expect_err("refused");
    let wanted = "/driver is another file than the staged one";
    assert!(refusal.ends_with(wanted), "{refusal}");
    assert_eq!(standing(&out), CORE);
    fs::remove_file(out.join("measure")).expect("removed");
    fs::create_dir(out.join("measure")).expect("a directory at a published name");
    let refusal = finish(&out, core(), &held, undriven).expect_err("refused");
    for fault in [
        "cannot be published",
        "the withdrawal behind it failed",
        "is a directory",
    ] {
        assert!(refusal.contains(fault), "{fault}: {refusal}");
    }
}

#[test]
fn a_staged_file_that_grows_past_its_limit_is_refused_by_its_size() {
    let scratch = Scratch::new("grown");
    let built = scratch.0.join("built");
    fs::write(&built, b"bytes").expect("written");
    let staged = Staged::copied(&built, &scratch.0, "measure", 5).expect("staged");
    assert!(staged.digest().is_ok());
    let mut grown = fs::OpenOptions::new();
    let grown = grown.append(true).open(&staged.path).expect("opens");
    std::io::Write::write_all(&mut &grown, b" and more").expect("written");
    let refusal = staged.digest().expect_err("the file has grown");
    assert!(
        refusal.ends_with(".measure.staged passes 5 bytes"),
        "{refusal}"
    );
    let read = std::io::Seek::stream_position(&mut &staged.held).expect("a position");
    assert_eq!(read, 6, "one byte past the limit");
}

#[test]
fn a_link_in_a_directory_others_may_write_is_refused_before_its_lock_is_made() {
    let scratch = Scratch::new("shared-link");
    let shared = scratch.0.join("shared");
    fs::create_dir(&shared).expect("made");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).expect("its mode is set");
    let path = shared.join("link");
    let path = path.to_str().expect("UTF-8");
    assert!(Link::point(path, &scratch.0, Duration::ZERO).is_err());
    assert!(!shared.join("link.lock").exists());
}

fn finish(
    out: &Path,
    staged: Vec<Staged>,
    held: &Link,
    driver: impl FnOnce() -> Result<Option<Staged>, String>,
) -> Result<(), String> {
    finish_by(out, staged, held, driver, sync_directory)
}

fn standing(out: &Path) -> [bool; 4] {
    NAMES.map(|name| out.join(name).exists())
}

/// `Syncs` records the path of each sync and the names that stand at the call, passes the first `sound` calls and fails each one behind them.
struct Syncs<'a> {
    out: &'a Path,
    sound: usize,
    seen: std::cell::RefCell<Vec<(PathBuf, [bool; 4])>>,
}

impl<'a> Syncs<'a> {
    fn failing(out: &'a Path, sound: usize) -> Self {
        let seen = std::cell::RefCell::default();
        Self { out, sound, seen }
    }

    fn sync(&self, path: &Path) -> Result<(), String> {
        let mut seen = self.seen.borrow_mut();
        seen.push((path.to_owned(), standing(self.out)));
        match seen.len() > self.sound {
            true => Err(format!("no sync {}", seen.len())),
            false => Ok(()),
        }
    }
}

const NONE: [bool; 4] = [false; 4];

const CORE: [bool; 4] = [true, true, true, false];

#[test]
fn a_build_withdraws_the_earlier_executables_ahead_of_a_sync_that_fails() {
    for sound in 0..3 {
        let scratch = Scratch::new("withdrawn-first");
        let (top, out) = (scratch.0.clone(), earlier(&scratch));
        assert_eq!(standing(&out), [true; 4]);
        let syncs = Syncs::failing(&out, sound);
        let limit = Duration::from_secs(30);
        let recipe = Path::new("absent.md");
        let refusal = built_by(&top, recipe, false, limit, |path| syncs.sync(path));
        assert_eq!(refusal, Err(format!("no sync {}", sound + 1)));
        assert_eq!(standing(&out), NONE);
        let places = [out.clone(), top.clone(), top.join("target")];
        let wanted = places.map(|path| (path, NONE));
        assert_eq!(*syncs.seen.borrow(), wanted[..=sound]);
    }
}

/// Mode 0300 lets a non-root owner remove entries but denies the read access needed to open the
/// directory for a sync.
#[test]
fn a_build_withdraws_the_earlier_executables_where_no_directory_can_be_opened_for_a_sync() {
    let scratch = Scratch::new("unreadable");
    let (top, out) = (scratch.0.clone(), earlier(&scratch));
    let set = |mode: u32| {
        for path in [&top, &top.join("target"), &out] {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("its mode is set");
        }
    };
    set(0o300);
    let limit = Duration::from_secs(30);
    let refusal = built_by(&top, Path::new("absent.md"), false, limit, |_| {
        Err("no sync".to_owned())
    });
    set(0o700);
    assert_eq!(refusal, Err("no sync".to_owned()));
    assert_eq!(standing(&out), NONE);
}

#[test]
fn a_sync_opens_a_directory_alone_and_waits_for_no_writer() {
    let scratch = Scratch::new("sync");
    assert_eq!(sync_directory(&scratch.0), Ok(()));
    let (pipe, file) = (scratch.0.join("fifo"), scratch.0.join("file"));
    fifo(&pipe);
    fs::write(&file, b"").expect("written");
    for path in [pipe, file] {
        let refusal = inside(move || sync_directory(&path)).expect_err("no directory");
        assert!(refusal.contains("Not a directory"), "{refusal}");
    }
}

fn bench(top: &Path) -> Result<(), String> {
    let driver = Path::new("campaign-perf/bench");
    regulars(
        top,
        &["Cargo.lock", "src/main.rs"].map(|name| driver.join(name)),
    )
}

#[test]
fn a_missing_bench_lock_leaves_the_two_products_published_and_names_its_cause() {
    let scratch = Scratch::new("bench-lock");
    let top = scratch.0.join("top");
    let sources = top.join("campaign-perf/bench/src");
    fs::create_dir_all(&sources).expect("made");
    fs::write(sources.join("main.rs"), b"fn main() {}\n").expect("written");
    let out = scratch.0.join("out");
    fs::create_dir(&out).expect("made");
    let built = scratch.0.join("built");
    fs::write(&built, b"bytes").expect("written");
    let held = Link::point(&link_in(&scratch), &top, Duration::ZERO).expect("pointed");
    let staged = ["measure", "kestrike-tools"]
        .map(|name| Staged::copy(&built, &out, name).expect("staged"))
        .into();
    let refusal = finish(&out, staged, &held, || bench(&top).map(|()| None))
        .expect_err("the driver step is refused");
    assert!(
        refusal.contains("campaign-perf/bench/Cargo.lock"),
        "{refusal}"
    );
    assert!(refusal.contains("stand published"), "{refusal}");
    for name in ["measure", "kestrike-tools"] {
        assert_eq!(fs::read(out.join(name)).expect("published"), b"bytes");
    }
    assert!(!out.join("driver").exists());
    fs::write(top.join("campaign-perf/bench/Cargo.lock"), b"").expect("written");
    assert_eq!(bench(&top), Ok(()));
    fs::remove_file(sources.join("main.rs")).expect("removed");
    assert!(bench(&top).is_err_and(|cause| cause.contains("campaign-perf/bench/src/main.rs")));
}

fn earlier(scratch: &Scratch) -> PathBuf {
    let out = scratch.0.join("target/campaign-perf");
    fs::create_dir_all(&out).expect("made");
    for name in NAMES {
        fs::write(out.join(name), b"earlier").expect("an earlier executable stands");
    }
    out
}

#[test]
fn a_refused_build_leaves_no_published_executable() {
    let scratch = Scratch::new("withdrawn");
    let out = earlier(&scratch);
    assert!(built(&scratch.0, Path::new("absent.md"), false, Duration::ZERO).is_err());
    for name in NAMES {
        assert!(!out.join(name).exists(), "{name}");
    }
    let linked = Scratch::new("linked-target");
    let elsewhere = linked.0.join("elsewhere");
    fs::create_dir(&elsewhere).expect("made");
    std::os::unix::fs::symlink(&elsewhere, linked.0.join("target")).expect("linked");
    let refusal = built(&linked.0, Path::new("absent.md"), false, Duration::ZERO)
        .expect_err("a linked target is refused");
    assert!(refusal.contains("target is no directory"), "{refusal}");
    let made = fs::read_dir(&elsewhere).expect("lists").count();
    assert_eq!(made, 0, "the build made an entry behind the link");
}

#[test]
fn a_build_waits_on_the_turn_another_build_holds_and_leaves_its_executables() {
    let scratch = Scratch::new("turn");
    let out = earlier(&scratch);
    let held = Lock::take(&scratch.0.join("target").join(TURN), Duration::ZERO).expect("taken");
    let refusal = built(
        &scratch.0,
        Path::new("absent.md"),
        false,
        Duration::from_millis(300),
    )
    .expect_err("the turn is held");
    assert!(refusal.contains("another holder held"), "{refusal}");
    for name in NAMES {
        assert_eq!(
            fs::read(out.join(name)).expect("kept"),
            b"earlier",
            "{name}"
        );
    }
    drop(held);
    let limit = Duration::from_secs(30);
    let refusal = built_by(&scratch.0, Path::new("absent.md"), false, limit, |_| {
        Err("no sync".to_owned())
    });
    assert_eq!(refusal, Err("no sync".to_owned()));
    assert!(NAMES.iter().all(|name| !out.join(name).exists()));
}

#[test]
fn a_staged_executable_publishes_its_bytes_at_mode_0755_and_leaves_no_staged_name() {
    let scratch = Scratch::new("publish");
    let built = scratch.0.join("built");
    fs::write(&built, b"new bytes").expect("the build is written");
    fs::set_permissions(&built, fs::Permissions::from_mode(0o600)).expect("its mode is set");
    let out = scratch.0.join("out");
    fs::create_dir(&out).expect("the out directory is made");
    fs::write(out.join("measure"), b"old bytes").expect("an earlier executable stands");
    Staged::copy(&built, &out, "measure")
        .expect("staged")
        .publish()
        .expect("published");
    let published = out.join("measure");
    assert_eq!(fs::read(&published).expect("reads"), b"new bytes");
    let mode = fs::metadata(&published)
        .expect("reads")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755);
    assert!(!out.join(".measure.staged").exists());
    drop(Staged::copy(&built, &out, "driver").expect("staged"));
    assert!(!out.join(".driver.staged").exists() && !out.join("driver").exists());
    let refusal = Staged::copy(&out, &out, "tools")
        .err()
        .expect("a directory is refused");
    assert!(refusal.contains("is no regular file"), "{refusal}");
    let source = scratch.0.join("fifo");
    fifo(&source);
    let place = out.clone();
    let refusal = inside(move || Staged::copy(&source, &place, "tools").err());
    let refusal = refusal.expect("a FIFO is refused");
    assert!(refusal.contains("is no regular file"), "{refusal}");
    let least = b"new bytes".len() as u64;
    assert!(Staged::copied(&built, &out, "tools", least).is_ok());
    let refusal = Staged::copied(&built, &out, "tools", least - 1).err();
    let refusal = refusal.expect("a file above the limit is refused");
    assert!(refusal.ends_with("built: it passes 8 bytes"), "{refusal}");
    assert!(!out.join(".tools.staged").exists());
}

#[test]
fn a_withdrawal_removes_the_four_names_and_refuses_a_directory() {
    let scratch = Scratch::new("withdraw");
    for name in ["measure", "kestrike-tools", "check"] {
        fs::write(scratch.0.join(name), b"x").expect("written");
    }
    withdraw(&scratch.0, &NAMES, sync_directory).expect("unpublished");
    for name in ["measure", "kestrike-tools", "check"] {
        assert!(!scratch.0.join(name).exists(), "{name}");
    }
    fs::create_dir(scratch.0.join("driver")).expect("a directory stands");
    assert!(
        withdraw(&scratch.0, &NAMES, sync_directory)
            .is_err_and(|refusal| refusal.contains("is a directory"))
    );
    fs::create_dir(scratch.0.join("measure")).expect("a directory stands at the first name");
    fs::write(scratch.0.join("check"), b"x").expect("written");
    let refusal = withdraw(&scratch.0, &NAMES, sync_directory).expect_err("two directories stand");
    assert_eq!(refusal.matches("is a directory").count(), 2, "{refusal}");
    assert!(!scratch.0.join("check").exists());
    let syncs = Syncs::failing(&scratch.0, 1);
    let refusal = withdraw(&scratch.0, &NAMES, |path| syncs.sync(path));
    assert!(refusal.is_err(), "two directories stand");
    assert_eq!(syncs.seen.borrow().len(), 1, "a sync behind the faults");
    let file = scratch.0.join("file");
    fs::write(&file, b"").expect("written");
    let beyond = crate::custody::remove_entry(&file.join("measure"));
    assert!(beyond.is_err_and(|refusal| refusal.contains("cannot be read")));
    let faults = withdraw(&file, &NAMES, sync_directory).expect_err("a file is no directory");
    let faults: Vec<&str> = faults.split("; ").collect();
    assert_eq!(faults.len(), NAMES.len() + 1, "{faults:?}");
    for (fault, name) in faults.iter().zip(NAMES) {
        assert!(
            fault.contains(&format!("/file/{name} cannot be read")),
            "{fault}"
        );
    }
    assert!(
        faults[NAMES.len()].contains("/file cannot be synced"),
        "{faults:?}"
    );
}

fn shell(script: &str) -> Result<(std::process::ExitStatus, String), String> {
    bounded(
        Path::new("/bin/sh"),
        &["-c".as_ref(), script.as_ref()],
        crate::building::RUN_LIMIT,
    )
}

#[test]
fn output_above_its_limit_is_drained_and_refused() {
    let refusal = shell("seq 1 200000").expect_err("the output passes its limit");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    assert!((4096..4096 + 256).contains(&refusal.len()), "{refusal}");
    let exact = "head -c 65536 /dev/zero | tr '\\0' a";
    let refusal = shell(exact).expect_err("output of the limit's length is refused");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let under = "head -c 65535 /dev/zero | tr '\\0' a";
    let (status, said) = shell(under).expect("read");
    assert!(status.success() && said.len() == 65535);
}

#[test]
fn a_run_s_output_holds_both_of_its_streams_under_one_limit() {
    let (status, said) = shell("echo out; echo err >&2").expect("read");
    assert!(status.success() && said == "out\nerr\n", "{said}");
    let loud = "head -c 65536 /dev/zero | tr '\\0' a >&2";
    let refusal = shell(loud).expect_err("standard error counts");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let split = "head -c 40000 /dev/zero | tr '\\0' a; head -c 30000 /dev/zero | tr '\\0' b >&2";
    let refusal = shell(split).expect_err("both streams count");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
}

fn pid_in(path: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text.trim().parse().expect("a process id");
        }
        assert!(
            Instant::now() < deadline,
            "{} stays unwritten",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_descendant_that_holds_the_output_open_ends_at_the_deadline_with_its_group() {
    let scratch = Scratch::new("held-open");
    let pidfile = scratch.0.join("descendant");
    let script = format!("sleep 60 & echo $! > '{}'; exit 0", pidfile.display());
    let started = Instant::now();
    let refusal = bounded(
        Path::new("/bin/sh"),
        &["-c".as_ref(), script.as_ref()],
        LAPSE,
    )
    .expect_err("the open output is refused");
    let reason = "held its output open past 4 seconds";
    assert!(refusal.ends_with(reason), "{refusal}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_leader_that_closes_its_output_and_runs_on_ends_at_the_deadline() {
    let scratch = Scratch::new("runs-on");
    let pidfile = scratch.0.join("leader");
    let script = format!(
        "echo $$ > '{}'; exec > /dev/null 2>&1; sleep 60",
        pidfile.display()
    );
    let started = Instant::now();
    let refusal = bounded(
        Path::new("/bin/sh"),
        &["-c".as_ref(), script.as_ref()],
        LAPSE,
    )
    .expect_err("the leader runs past its limit");
    assert!(refusal.ends_with("ran past 4 seconds"), "{refusal}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_leader_whose_descendant_holds_its_output_stays_unreaped_until_the_output_ends() {
    let scratch = Scratch::new("unreaped");
    let pidfile = scratch.0.join("leader");
    let release = scratch.0.join("release");
    let script = format!(
        "echo $$ > '{}'; while [ ! -e '{}' ]; do sleep 0.01; done & exit 0",
        pidfile.display(),
        release.display()
    );
    let watched = pidfile.clone();
    let watcher = std::thread::spawn(move || {
        let pid = pid_in(&watched);
        let state = || {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let (_, rest) = stat.rsplit_once(')')?;
            rest.split_whitespace().next().map(str::to_owned)
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !matches!(state().as_deref(), None | Some("Z")) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        // Several of the reader's 20 ms polls pass while the descendant holds the output.
        std::thread::sleep(Duration::from_millis(200));
        let held = state();
        fs::write(&release, b"").expect("the descendant is released");
        held
    });
    let (status, _) = bounded(
        Path::new("/bin/sh"),
        &["-c".as_ref(), script.as_ref()],
        Duration::from_secs(30),
    )
    .expect("the output ends inside the limit");
    assert!(status.success(), "{status}");
    let state = watcher.join().expect("the watcher ends");
    assert_eq!(
        state.as_deref(),
        Some("Z"),
        "the leader was reaped while its output stood open"
    );
}

const PATHLESS: &str = "CHECK_PATHLESS_CASE";

#[test]
fn a_timeout_ends_the_group_with_no_program_on_the_path() {
    if let Some(dir) = std::env::var_os(PATHLESS) {
        let dir = PathBuf::from(dir);
        let sleep = std::env::var("CHECK_SLEEP").expect("the sleep program");
        for (case, ending) in [("live", "wait"), ("exited", "exit 0")] {
            let pidfile = dir.join(case);
            let script = format!("'{sleep}' 60 & echo $! > '{}'; {ending}", pidfile.display());
            let refusal = bounded(
                Path::new("/bin/sh"),
                &["-c".as_ref(), script.as_ref()],
                LAPSE,
            )
            .expect_err("the deadline passes");
            assert!(refusal.ends_with("past 4 seconds"), "{case}: {refusal}");
            let pid = pid_in(&pidfile);
            assert!(
                gone(pid),
                "{case}: the descendant {pid} outlived the deadline"
            );
        }
        return;
    }
    let paths = std::env::var_os("PATH").expect("a path");
    let sleep = std::env::split_paths(&paths)
        .map(|dir| dir.join("sleep"))
        .find(|path| path.is_file())
        .expect("a sleep program");
    let scratch = Scratch::new("pathless");
    let status = Command::new(std::env::current_exe().expect("the test executable"))
        .args([
            "building_tests::a_timeout_ends_the_group_with_no_program_on_the_path",
            "--exact",
            "--test-threads=1",
        ])
        .env_clear()
        .env("PATH", "")
        .env(PATHLESS, &scratch.0)
        .env("CHECK_SLEEP", &sleep)
        .output()
        .expect("the child starts");
    assert!(status.status.success(), "{status:?}");
}

#[test]
fn a_line_past_the_limit_is_refused_and_a_line_at_it_is_read() {
    let mut text = vec![b'a'; LINE_LIMIT];
    text.push(b'\n');
    text.extend_from_slice(b"last");
    let mut seen = Vec::new();
    lines(&text[..], |line| seen.push(line.len())).expect("read");
    assert_eq!(seen, [LINE_LIMIT, 4]);
    let over = vec![b'a'; LINE_LIMIT + 1];
    let mut count = 0;
    let refused = lines(&over[..], |_| count += 1);
    assert!(refused.is_err_and(|error| error.to_string().contains("passes")));
    assert_eq!(count, 0);
    let last = vec![b'a'; LINE_LIMIT];
    let mut seen = Vec::new();
    lines(&last[..], |line| seen.push(line.len())).expect("a last line at the limit is read");
    assert_eq!(seen, [LINE_LIMIT]);
}

#[test]
fn the_build_s_output_keeps_two_records_of_the_wanted_bin_target_at_most() {
    let record = |kind: &str, name: &str, executable: &str| {
        format!(
            "{{\"reason\":\"compiler-artifact\",\"package_id\":\"p\",\"manifest_path\":\"/m\",\"target\":{{\"kind\":[\"{kind}\"],\"crate_types\":[\"{kind}\"],\"name\":\"{name}\",\"src_path\":\"/s\"}},\"executable\":{executable},\"fresh\":true}}"
        )
    };
    let tools = record("bin", "kestrike-tools", "\"/t/release/kestrike-tools\"");
    let others = [
        record("lib", "kestrike-tools", "null"),
        record("bin", "kestrike-measure", "\"/t/release/kestrike-measure\""),
        record("test", "kestrike-tools", "\"/t/release/deps/tools\""),
        record("bin", "kestrike-tools-more", "\"/t/release/more\""),
    ];
    let mut said = Said::of("kestrike-tools");
    for _ in 0..1000 {
        for other in &others {
            assert!(said.message(other.as_bytes()));
        }
    }
    assert!(!said.message(b"{\"reason\":\"build-finished\",\"success\":true}"));
    assert!(said.artifacts.is_empty() && artifact(&said.artifacts).is_err());
    assert!(said.message(tools.as_bytes()));
    let found = artifact(&said.artifacts);
    assert_eq!(found, Ok(PathBuf::from("/t/release/kestrike-tools")));
    for _ in 0..1000 {
        assert!(said.message(tools.as_bytes()));
    }
    assert_eq!(said.artifacts.len(), 2);
    assert!(artifact(&said.artifacts).is_err());
}

#[test]
fn the_one_executable_cargo_names_is_the_artifact() {
    let tools = "{\"reason\":\"compiler-artifact\",\"package_id\":\"t\",\"target\":{\"name\":\"kestrike-tools\"},\"executable\":\"/t/x86_64-unknown-linux-gnu/release/kestrike-tools\",\"fresh\":true}";
    let library = "{\"reason\":\"compiler-artifact\",\"package_id\":\"l\",\"executable\":null,\"fresh\":true}";
    let lines = [library.to_owned(), tools.to_owned()];
    assert_eq!(
        artifact(&lines),
        Ok(PathBuf::from(
            "/t/x86_64-unknown-linux-gnu/release/kestrike-tools"
        ))
    );
    assert!(artifact(&[library.to_owned()]).is_err());
    assert!(artifact(&[tools.to_owned(), tools.to_owned()]).is_err());
    let escaped = tools.replace("/t/", "/t\\\\/");
    assert!(artifact(&[escaped]).is_err());
    let relative = tools.replace("\"/t/", "\"t/");
    assert!(artifact(&[relative]).is_err());
}

const STAND_IN: &str = "CHECK_STAND_IN_BUILD";

const SURVEY: &str = "CHECK_STAND_IN_SURVEY";

const CARGO: &str = r#"#!/bin/sh
set -e
scratch="$CHECK_STAND_IN_BUILD"
mode="$(cat "$scratch/mode")"
{ printf '[%s]' "$@"; printf ' | target %s | incremental %s\n' "$CARGO_TARGET_DIR" "$CARGO_INCREMENTAL"; } >> "$scratch/cargo.log"
case "$*" in
  "build "*" --bin kestrike-measure --message-format=json-render-diagnostics")
    name=kestrike-measure ;;
  "build "*" --bin kestrike-tools") name=kestrike-tools ;;
  "build "*" --bin driver") name=driver ;;
  *) exit 9 ;;
esac
record() {
  printf '{"reason":"compiler-artifact","package_id":"p","manifest_path":"/m","target":{"kind":["bin"],"crate_types":["bin"],"name":"%s","src_path":"/s"},"executable":"%s","fresh":false}\n' \
    "$1" "$CARGO_TARGET_DIR/release/$1"
}
mkdir -p "$CARGO_TARGET_DIR/release" "$scratch/top/target/release"
cp "$scratch/$name.body" "$CARGO_TARGET_DIR/release/$name"
echo 'another build' > "$scratch/top/target/release/$name"
echo 'another target' > "$CARGO_TARGET_DIR/release/stranger"
record stranger
if [ "$mode $name" != "stranger kestrike-measure" ]; then record "$name"; fi
echo '{"reason":"build-finished","success":true}'
if [ "$mode $name" = "cargo kestrike-measure" ]; then exit 101; fi
"#;

const TOOLS_BODY: &str = r#"#!/bin/sh
mode="$(cat "$CHECK_STAND_IN_BUILD/mode")"
{ printf '[%s]' "$@"; echo; } >> "$CHECK_STAND_IN_BUILD/tools.log"
if [ "$2" = cargo-config ]; then
  if [ "$mode" = config ]; then echo 'cargo-config: the cargo configuration sets profile'; exit 1; fi
  exit 0
fi
digest="$(sha256sum < "$3")" || exit 2
passed="${digest%% *}  passed"
case "$mode" in
  refused) echo "${digest%% *}  refused x::tests::y: a test module"; exit 1 ;;
  silent) ;;
  failed) echo "$passed"; exit 1 ;;
  other) echo x | sha256sum | sed 's/  -$/  passed/' ;;
  replaced) echo x > "$3.new"; mv "$3.new" "$3"; echo "$passed" ;;
  written) echo x >> "$3"; echo "$passed" ;;
  loud) echo "${digest%% *}  refused first::tests::y: a test module"; seq 1 20000; exit 1 ;;
  *) echo "$passed" ;;
esac
"#;

struct StandIn {
    scratch: Scratch,
    result: String,
}

impl StandIn {
    fn build(case: &str, mode: &str, environment: &[(&str, &str)]) -> Self {
        let scratch = Scratch::new(case);
        let top = scratch.0.join("top");
        let sources = top.join("campaign-perf/bench/src");
        fs::create_dir_all(&sources).expect("made");
        fs::write(sources.join("main.rs"), b"fn main() {}\n").expect("written");
        fs::write(top.join("campaign-perf/bench/Cargo.lock"), b"").expect("written");
        fs::write(top.join("Cargo.toml"), b"[workspace]\n").expect("written");
        fs::write(top.join("Cargo.lock"), b"").expect("written");
        let linked = match mode {
            "lock" => Some("Cargo.lock"),
            "manifest" => Some("Cargo.toml"),
            "driver" => Some("campaign-perf/bench/Cargo.lock"),
            _ => None,
        };
        if let Some(name) = linked {
            fs::remove_file(top.join(name)).expect("removed");
            std::os::unix::fs::symlink(top.join("recipe.md"), top.join(name)).expect("linked");
        }
        let line = crate::recipe::command();
        let recipe = format!("{}\n\n```bash\n{line}\n```\n", crate::recipe::SECTION);
        fs::write(top.join("recipe.md"), recipe).expect("written");
        let bin = scratch.0.join("bin");
        fs::create_dir(&bin).expect("made");
        crate::custody_tests::script(&bin.join("cargo"), CARGO);
        fs::write(scratch.0.join("kestrike-measure.body"), b"measure\n").expect("written");
        fs::write(scratch.0.join("driver.body"), b"driver\n").expect("written");
        fs::write(scratch.0.join("kestrike-tools.body"), TOOLS_BODY).expect("written");
        fs::write(scratch.0.join("mode"), mode).expect("written");
        let own = std::env::current_exe().expect("the test executable");
        let started = match mode {
            "published" => {
                let out = top.join(OUT);
                fs::create_dir_all(&out).expect("made");
                // Only the `cp` child opens the destination for writing; `status()` waits for its exit, so its write
                // descriptor is closed before this branch returns the executable path.
                let mut copy = Command::new("cp");
                copy.arg(&own).arg(out.join(CHECK_NAME));
                assert!(copy.status().expect("cp starts").success());
                out.join(CHECK_NAME)
            }
            _ => own,
        };
        let ran = Command::new(started)
            .args([
                "building_tests::a_build_over_stand_ins_for_cargo_publishes_what_the_recipe_s_line_builds",
                "--exact",
                "--test-threads=1",
            ])
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env(STAND_IN, &scratch.0)
            .env(LINK, scratch.0.join("link"))
            .envs(environment.iter().copied())
            .output()
            .expect("the child starts");
        assert!(ran.status.success(), "{case}: {ran:?}");
        let result = fs::read_to_string(scratch.0.join("result")).expect("the child's result");
        Self { scratch, result }
    }

    fn published(&self) -> Vec<&'static str> {
        let out = self.scratch.0.join("top/target/campaign-perf");
        let entries = fs::read_dir(&out).expect("the out directory lists");
        let found: Vec<String> = entries
            .map(|entry| entry.expect("an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        let known = |name: &String| NAMES.contains(&name.as_str());
        assert!(found.iter().all(known), "{found:?}");
        (NAMES.into_iter())
            .filter(|name| found.iter().any(|found| found == name))
            .collect()
    }

    fn cargo_runs(&self) -> Vec<String> {
        let log = fs::read_to_string(self.scratch.0.join("cargo.log")).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }
}

/// The stand-ins log each argument in brackets. No argument here holds a space.
fn framed(words: &str) -> String {
    words.split(' ').map(|word| format!("[{word}]")).collect()
}

#[test]
fn a_build_over_stand_ins_for_cargo_publishes_what_the_recipe_s_line_builds() {
    if let Some(scratch) = std::env::var_os(STAND_IN) {
        let scratch = PathBuf::from(scratch);
        let survey = std::env::var_os(SURVEY).is_some();
        let limit = Duration::from_secs(30);
        let top = scratch.join("top");
        let syncs = std::cell::RefCell::new(String::new());
        let sync = |path: &Path| {
            let stands = |name: &str| top.join("target").join(name).exists();
            let stand = [NATIVE, "campaign-perf-bench", "campaign-perf/measure"].map(stands);
            let place = path.strip_prefix(&top).expect("a path of the checkout");
            let line = format!("{} {stand:?}\n", place.display());
            syncs.borrow_mut().push_str(&line);
            let turn = Lock::take(&top.join("target").join(TURN), Duration::ZERO).err();
            let turn = turn.expect("the build holds its turn at each sync");
            assert!(turn.contains("another holder held"), "{turn}");
            sync_directory(path)
        };
        let result = built_by(&top, Path::new("recipe.md"), survey, limit, sync);
        fs::write(scratch.join("syncs"), syncs.take()).expect("written");
        let result = result.err().unwrap_or_else(|| "built".to_owned());
        fs::write(scratch.join("result"), result).expect("written");
        return;
    }
    let whole = StandIn::build("stand-in", "good", &[]);
    assert_eq!(whole.result, "built");
    assert_eq!(whole.published(), NAMES);
    let top = whole.scratch.0.join("top");
    let link = link_in(&whole.scratch);
    let resolved = fs::canonicalize(&top).expect("the checkout resolves");
    assert_eq!(fs::read_link(&link).expect("the link reads"), resolved);
    let target = top.join("target");
    let shown = target.display();
    let json = "--message-format=json-render-diagnostics";
    let runs = [
        (
            format!(
                "build --locked --release {json} --manifest-path {link}/Cargo.toml -p kestrike-tools \
                 --bin kestrike-tools"
            ),
            NATIVE,
        ),
        (
            format!(
                "build --manifest-path {link}/Cargo.toml -v --locked --release -p kestrike --features measure \
                 --bin kestrike-measure {json}"
            ),
            NATIVE,
        ),
        (
            format!(
                "build --locked --release {json} --manifest-path {link}/campaign-perf/bench/Cargo.toml \
                 --bin driver"
            ),
            "campaign-perf-bench",
        ),
    ]
    .map(|(words, target)| {
        let framed = framed(&words);
        format!("{framed} | target {shown}/{target} | incremental 0")
    });
    assert_eq!(whole.cargo_runs(), runs);
    let syncs = fs::read_to_string(whole.scratch.0.join("syncs")).expect("reads");
    let wanted = "\
target/campaign-perf [false, false, false]
 [false, false, false]
target [false, false, false]
target [true, false, false]
target/campaign-perf [true, false, true]
target [true, true, true]
target/campaign-perf [true, true, true]
";
    assert_eq!(
        syncs, wanted,
        "each new directory stands ahead of its parent's sync"
    );
    let out = target.join("campaign-perf");
    for (name, body) in [
        ("measure", "measure\n"),
        ("kestrike-tools", TOOLS_BODY),
        ("driver", "driver\n"),
    ] {
        let published = fs::read_to_string(out.join(name)).expect("reads");
        assert_eq!(published, body, "{name}");
    }
    let asked = |stand_in: &StandIn| {
        let top = stand_in.scratch.0.join("top");
        let staged = top.join("target/campaign-perf/.measure.staged");
        let (top, staged) = (top.display(), staged.display());
        let config = format!(
            "{top} cargo-config check --directory {top} --assigned CARGO_TARGET_DIR \
                 --assigned CARGO_PROFILE_DEV_OPT_LEVEL --assigned CARGO_PROFILE_DEV_DEBUG"
        );
        let symbols = format!("{top} measure-symbols {staged}");
        format!("{}\n{}\n", framed(&config), framed(&symbols))
    };
    let tools_log = |stand_in: &StandIn| {
        fs::read_to_string(stand_in.scratch.0.join("tools.log")).expect("reads")
    };
    assert_eq!(tools_log(&whole), asked(&whole));
    let length = |path: &Path| fs::metadata(path).expect("reads").len();
    let own = std::env::current_exe().expect("the test executable");
    assert_eq!(length(&out.join("check")), length(&own));
    let survey = StandIn::build("stand-in-survey", "good", &[(SURVEY, "1")]);
    assert_eq!(survey.result, "built");
    assert_eq!(survey.published(), NAMES[..3]);
    assert_eq!(survey.cargo_runs().len(), 2);
    assert_eq!(tools_log(&survey), asked(&survey));
    let undriven = StandIn::build("stand-in-driver", "driver", &[]);
    let cause = "campaign-perf/bench/Cargo.lock is no regular file";
    assert!(undriven.result.contains(cause), "{}", undriven.result);
    assert_eq!(undriven.published(), NAMES[..3]);
}

#[test]
fn a_build_that_runs_from_the_published_check_publishes_that_check_again() {
    let again = StandIn::build("stand-in-published", "published", &[]);
    assert_eq!(again.result, "built");
    assert_eq!(again.published(), NAMES);
    let published = again.scratch.0.join("top").join(OUT).join(CHECK_NAME);
    let own = std::env::current_exe().expect("the test executable");
    let bytes = |path: &Path| fs::read(path).expect("reads");
    assert!(
        bytes(&published) == bytes(&own),
        "the published check holds the bytes of the program that ran the build"
    );
}

#[test]
fn a_build_over_stand_ins_publishes_nothing_behind_a_refused_measure_or_environment() {
    let environment = |name: &'static str| [(name, "x")];
    let survey = [(SURVEY, "1")];
    let digest = "the measure executable of SHA-256";
    let bytes = ".measure.staged holds other bytes than measure-symbols passed";
    let kept = "exited exit status: 1, and its output reaches 65536 bytes; it opens:";
    for (case, environment, refusal, runs) in [
        ("refused", &[][..], digest, 2),
        ("silent", &[], digest, 2),
        ("failed", &[], digest, 2),
        ("other", &[], digest, 2),
        ("replaced", &[], ".measure.staged is another file", 2),
        ("written", &[], bytes, 2),
        ("loud", &[], kept, 2),
        ("loud", &[], "refused first::tests::y", 2),
        ("refused", &survey, digest, 2),
        ("failed", &survey, digest, 2),
        ("other", &survey, digest, 2),
        ("config", &[], "the cargo configuration sets profile", 1),
        ("config", &survey, "the cargo configuration sets profile", 1),
        ("stranger", &[], "Cargo names 0 executables", 2),
        ("cargo", &[], "exited exit status: 101", 2),
        ("lock", &survey, "Cargo.lock is no regular file", 0),
        ("manifest", &survey, "Cargo.toml is no regular file", 0),
        ("good", &environment("RUSTFLAGS"), "sets RUSTFLAGS", 0),
        (
            "good",
            &environment("CARGO_RESOLVER_LOCKFILE_PATH"),
            "sets CARGO_RESOLVER_LOCKFILE_PATH",
            0,
        ),
    ] {
        let refused = StandIn::build(&format!("stand-in-{case}"), case, environment);
        assert!(
            refused.result.contains(refusal),
            "{case}: {}",
            refused.result
        );
        assert!(refused.published().is_empty(), "{case}");
        assert_eq!(refused.cargo_runs().len(), runs, "{case}");
    }
}
