use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use crate::building::{
    Capture, LINE_LIMIT, LINK, Link, NAMES, Said, Staged, TURN, artifact, assignments, bench,
    bounded, built, executable, finish, lines, listed, probed, refused, unpublish,
};
use crate::custody::Lock;
use crate::custody_tests::Scratch;
use crate::system_tests::gone;

fn recipe_in(scratch: &Scratch, block: &str) -> &'static Path {
    let text = format!("{}\n\n```bash\n{block}\n```\n", crate::recipe::SECTION);
    fs::write(scratch.0.join("recipe.md"), text).expect("the recipe is written");
    Path::new("recipe.md")
}

#[test]
fn a_recipe_with_no_measure_line_or_two_is_refused_by_its_name() {
    let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
    for (block, count) in [("cargo build", 0), (&*format!("{line}\n{line}"), 2)] {
        let scratch = Scratch::new("lines");
        let recipe = recipe_in(&scratch, block);
        let refusal = assignments(&scratch.0, recipe).expect_err("the recipe is refused");
        assert!(refusal.starts_with("recipe.md: "), "{refusal}");
        assert!(
            refusal.contains(&format!("holds {count} measure build lines")),
            "{refusal}"
        );
    }
}

#[test]
fn an_absent_recipe_is_refused_by_its_name() {
    let scratch = Scratch::new("absent");
    let refusal = assignments(&scratch.0, Path::new("absent.md")).expect_err("refused");
    assert!(
        refusal.starts_with("absent.md: cannot be read"),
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
    let section = text
        .split_once(crate::recipe::SECTION)
        .and_then(|(_, rest)| rest.split("\n## ").next())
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
fn the_one_executable_line_names_the_measure_executable() {
    let said = "   Compiling kestrike v0.1.0\n  Executable unittests src/lib.rs (target/release/deps/kestrike-0a1b)\n";
    assert_eq!(executable(said), Ok("target/release/deps/kestrike-0a1b"));
    let two = format!("{said}{said}");
    assert!(executable(&two).is_err());
    assert!(executable("  Executable `target/release/deps/kestrike-0a1b`\n").is_err());
}

#[test]
fn the_probe_passes_on_one_passing_result_line_alone() {
    let ok = "running 1 test\ntest x ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n";
    assert!(probed(true, ok));
    assert!(!probed(false, ok));
    assert!(!probed(
        true,
        "test result: ok. 0 passed; 0 failed; 0 ignored\n"
    ));
    assert!(!probed(
        true,
        "test result: FAILED. 0 passed; 1 failed; 0 ignored\n"
    ));
    assert!(!probed(true, &format!("{ok}{ok}")));
}

#[test]
fn the_listing_holds_the_measure_case_and_no_armed_case() {
    let measure = "storage::device::spdk::hardware_tests::cell::measure::measure: test";
    assert_eq!(listed(&format!("a: test\n{measure}\n")), Ok(()));
    assert!(listed("a: test\n").is_err());
    assert!(listed(&format!("other::{measure}\n")).is_err());
    assert!(listed(&format!("{measure}_again: test\n")).is_err());
    let armed = [
        "an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it",
        "a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum",
    ];
    for name in armed {
        assert!(listed(&format!("{measure}\nstorage::x::{name}: test\n")).is_err());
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
    let refusal = built(
        &scratch.0,
        Path::new("absent.md"),
        false,
        Duration::from_secs(30),
    )
    .expect_err("the recipe is absent");
    assert!(refusal.contains("absent.md"), "{refusal}");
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
}

#[test]
fn unpublishing_removes_the_four_names_and_refuses_a_directory() {
    let scratch = Scratch::new("unpublish");
    for name in ["measure", "kestrike-tools", "check"] {
        fs::write(scratch.0.join(name), b"x").expect("written");
    }
    unpublish(&scratch.0).expect("unpublished");
    for name in ["measure", "kestrike-tools", "check"] {
        assert!(!scratch.0.join(name).exists(), "{name}");
    }
    fs::create_dir(scratch.0.join("driver")).expect("a directory stands");
    assert!(unpublish(&scratch.0).is_err_and(|refusal| refusal.contains("is a directory")));
    let file = scratch.0.join("file");
    fs::write(&file, b"").expect("written");
    let beyond = crate::custody::remove_entry(&file.join("measure"));
    assert!(beyond.is_err_and(|refusal| refusal.contains("cannot be read")));
}

#[test]
fn a_listing_longer_than_the_part_the_check_reads_is_read_whole() {
    let measure = "storage::device::spdk::hardware_tests::cell::measure::measure: test";
    let script = format!("seq 1 200000; echo '{measure}'");
    let (status, said) = bounded(
        Path::new("/bin/sh"),
        &["-c", &script],
        Capture::Stdout,
        16 << 20,
        crate::building::RUN_LIMIT,
    )
    .expect("the listing is read");
    assert!(status.success(), "{status}");
    assert!(said.len() > 65536, "{}", said.len());
    assert_eq!(listed(&said), Ok(()));
}

fn shell(
    script: &str,
    capture: Capture,
    limit: usize,
) -> Result<(std::process::ExitStatus, String), String> {
    bounded(
        Path::new("/bin/sh"),
        &["-c", script],
        capture,
        limit,
        crate::building::RUN_LIMIT,
    )
}

#[test]
fn output_above_its_limit_is_drained_and_refused() {
    let refusal =
        shell("seq 1 200000", Capture::Stdout, 65536).expect_err("the output passes its limit");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let exact = "head -c 65536 /dev/zero | tr '\\0' a";
    let refusal =
        shell(exact, Capture::Stdout, 65536).expect_err("output of the limit's length is refused");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let under = "head -c 65535 /dev/zero | tr '\\0' a";
    let (status, said) = shell(under, Capture::Stdout, 65536).expect("read");
    assert!(status.success() && said.len() == 65535);
}

#[test]
fn the_probe_s_capture_holds_standard_error_under_its_limit_and_its_result_line() {
    let result = "echo 'test result: ok. 1 passed; 0 failed; 0 ignored' >&2";
    let (status, said) = shell(result, Capture::Combined, 65536).expect("read");
    assert!(probed(status.success(), &said), "{said}");
    let (status, said) = shell(result, Capture::Stdout, 65536).expect("read");
    assert!(!probed(status.success(), &said), "{said}");
    let loud = "head -c 65536 /dev/zero | tr '\\0' a >&2";
    let refusal = shell(loud, Capture::Combined, 65536).expect_err("standard error counts");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let split = "head -c 40000 /dev/zero | tr '\\0' a; head -c 30000 /dev/zero | tr '\\0' b >&2";
    let refusal = shell(split, Capture::Combined, 65536).expect_err("both streams count");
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
        &["-c", &script],
        Capture::Stdout,
        65536,
        Duration::from_secs(1),
    )
    .expect_err("the open output is refused");
    let reason = "held its output open past 1 seconds";
    assert!(refusal.ends_with(reason), "{refusal}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_leader_that_closes_its_output_and_runs_on_ends_at_the_deadline() {
    let scratch = Scratch::new("runs-on");
    let pidfile = scratch.0.join("leader");
    let script = format!(
        "echo $$ > '{}'; exec > /dev/null; sleep 60",
        pidfile.display()
    );
    let started = Instant::now();
    let refusal = bounded(
        Path::new("/bin/sh"),
        &["-c", &script],
        Capture::Stdout,
        65536,
        Duration::from_secs(1),
    )
    .expect_err("the leader runs past its limit");
    assert!(refusal.ends_with("ran past 1 seconds"), "{refusal}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(gone(pid_in(&pidfile)));
}

#[test]
fn a_leader_whose_descendant_holds_its_output_stays_unreaped_until_the_output_ends() {
    let scratch = Scratch::new("unreaped");
    let pidfile = scratch.0.join("leader");
    let script = format!("echo $$ > '{}'; sleep 2 & exit 0", pidfile.display());
    let watched = pidfile.clone();
    let watcher = std::thread::spawn(move || {
        let pid = pid_in(&watched);
        std::thread::sleep(Duration::from_millis(700));
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok();
        stat.and_then(|stat| {
            let (_, rest) = stat.rsplit_once(')')?;
            rest.split_whitespace().next().map(str::to_owned)
        })
    });
    let (status, _) = bounded(
        Path::new("/bin/sh"),
        &["-c", &script],
        Capture::Stdout,
        65536,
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
                &["-c", &script],
                Capture::Stdout,
                65536,
                Duration::from_secs(1),
            )
            .expect_err("the deadline passes");
            assert!(refusal.ends_with("past 1 seconds"), "{case}: {refusal}");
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
fn the_build_s_output_keeps_two_lines_of_a_kind_at_most() {
    let tools = "{\"reason\":\"compiler-artifact\",\"package_id\":\"t\",\"executable\":\"/t/release/kestrike-tools\",\"fresh\":true}";
    let library = "{\"reason\":\"compiler-artifact\",\"package_id\":\"l\",\"executable\":null,\"fresh\":true}";
    let mut said = Said::default();
    for _ in 0..1000 {
        assert!(said.message(tools.as_bytes()));
        assert!(said.message(library.as_bytes()));
    }
    assert!(!said.message(b"{\"reason\":\"build-finished\",\"success\":true}"));
    assert_eq!(said.artifacts.len(), 2);
    assert!(artifact(&said.artifacts).is_err());
    let mut one = Said::default();
    assert!(one.message(library.as_bytes()) && one.message(tools.as_bytes()));
    assert_eq!(
        artifact(&one.artifacts),
        Ok(PathBuf::from("/t/release/kestrike-tools"))
    );
    for _ in 0..1000 {
        said.diagnostic("  Executable unittests src/lib.rs (target/release/deps/kestrike-0a1b)");
        said.diagnostic("   Compiling kestrike v0.1.0");
    }
    assert_eq!(said.executables.lines().count(), 2);
    assert!(executable(&said.executables).is_err());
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
printf '%s | tick %s | target %s\n' "$*" "${TICK-unset}" "$CARGO_TARGET_DIR" >> "$scratch/cargo.log"
case "$*" in
  "test "*)
    built="$CARGO_TARGET_DIR/release/deps/kestrike-0a1b"
    mkdir -p "$CARGO_TARGET_DIR/release/deps"
    { printf '#!/bin/sh\ntick=%s\n' "${TICK-unset}"; cat "$scratch/measure.body"; } > "$built"
    chmod 755 "$built"
    echo '   Compiling kestrike v0.1.0' >&2
    echo '  Executable unittests src/lib.rs (target/release/deps/kestrike-0a1b)' >&2 ;;
  *"--bin kestrike-tools" | *"--bin driver")
    for name; do :; done
    mkdir -p "$CARGO_TARGET_DIR/release"
    echo "$name" > "$CARGO_TARGET_DIR/release/$name"
    printf '{"reason":"compiler-artifact","package_id":"p","executable":"%s","fresh":false}\n' \
      "$CARGO_TARGET_DIR/release/$name"
    echo '{"reason":"build-finished","success":true}' ;;
  *) exit 9 ;;
esac
"#;

const MEASURE_BODY: &str = r#"mode="$(cat "$CHECK_STAND_IN_BUILD/mode")"
case "$1" in
  --list)
    echo 'storage::device::spdk::hardware_tests::cell::measure::measure: test'
    if [ "$mode" = armed ]; then
      echo 'storage::x::an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it: test'
    fi ;;
  *)
    if [ "$tick" = shipped ] && [ "$mode" != probe ]; then
      echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out'
    else
      echo 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out'
      exit 101
    fi ;;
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
        let line = "TICK=shipped cargo test --locked -p kestrike --lib --release --no-run";
        let recipe = format!("{}\n\n```bash\n{line}\n```\n", crate::recipe::SECTION);
        fs::write(top.join("recipe.md"), recipe).expect("written");
        let bin = scratch.0.join("bin");
        fs::create_dir(&bin).expect("made");
        crate::custody_tests::script(&bin.join("cargo"), CARGO);
        fs::write(scratch.0.join("measure.body"), MEASURE_BODY).expect("written");
        fs::write(scratch.0.join("mode"), mode).expect("written");
        let ran = Command::new(std::env::current_exe().expect("the test executable"))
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

#[test]
fn a_build_over_stand_ins_for_cargo_publishes_what_the_recipe_s_line_builds() {
    if let Some(scratch) = std::env::var_os(STAND_IN) {
        let scratch = PathBuf::from(scratch);
        let survey = std::env::var_os(SURVEY).is_some();
        let limit = Duration::from_secs(30);
        let result = built(&scratch.join("top"), Path::new("recipe.md"), survey, limit);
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
        format!(
            "test --locked --manifest-path {link}/Cargo.toml -p kestrike --lib --release --no-run \
             | tick shipped | target {shown}"
        ),
        format!(
            "build --locked --release {json} --manifest-path {link}/Cargo.toml -p kestrike-tools \
             --bin kestrike-tools | tick unset | target {shown}"
        ),
        format!(
            "build --locked --release {json} --manifest-path {link}/campaign-perf/bench/Cargo.toml \
             --bin driver | tick unset | target {shown}/campaign-perf-bench"
        ),
    ];
    assert_eq!(whole.cargo_runs(), runs);
    let out = target.join("campaign-perf");
    let measure = format!("#!/bin/sh\ntick=shipped\n{MEASURE_BODY}");
    assert_eq!(
        fs::read_to_string(out.join("measure")).expect("reads"),
        measure
    );
    let tools = fs::read_to_string(out.join("kestrike-tools")).expect("reads");
    assert_eq!(tools, "kestrike-tools\n");
    assert_eq!(
        fs::read_to_string(out.join("driver")).expect("reads"),
        "driver\n"
    );
    let length = |path: &Path| fs::metadata(path).expect("reads").len();
    let own = std::env::current_exe().expect("the test executable");
    assert_eq!(length(&out.join("check")), length(&own));
    let survey = StandIn::build("stand-in-survey", "good", &[(SURVEY, "1")]);
    assert_eq!(survey.result, "built");
    assert_eq!(survey.published(), NAMES[..3]);
    assert_eq!(survey.cargo_runs().len(), 2);
}

#[test]
fn a_build_over_stand_ins_publishes_nothing_behind_a_refused_measure_or_environment() {
    let tick = "the environment sets TICK, which the measure build line of recipe.md assigns";
    for (case, mode, environment, refusal, runs) in [
        (
            "probe",
            "probe",
            &[][..],
            "the measure executable is refused",
            1,
        ),
        ("armed", "armed", &[], "lists the armed case", 1),
        (
            "flags",
            "good",
            &[("RUSTFLAGS", "-Cdebuginfo=0")],
            "sets RUSTFLAGS",
            0,
        ),
        ("taken", "good", &[("TICK", "other")], tick, 0),
    ] {
        let refused = StandIn::build(&format!("stand-in-{case}"), mode, environment);
        assert!(
            refused.result.contains(refusal),
            "{case}: {}",
            refused.result
        );
        assert!(refused.published().is_empty(), "{case}");
        assert_eq!(refused.cargo_runs().len(), runs, "{case}");
    }
}
