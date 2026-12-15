use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use crate::building::{
    Link, Staged, artifact, assignments, bench, bounded, built, executable, finish, listed, probed,
    refused, unpublish,
};

/// Each case gets a fresh directory by exclusive create under the system's temporary directory.
/// `Scratch` attempts to remove the directory and its contents on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let base = std::env::temp_dir();
        for attempt in 0..100u32 {
            let path = base.join(format!("check-{case}-{}-{attempt}", std::process::id()));
            if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Self(path);
            }
        }
        panic!(
            "no scratch directory could be made under {}",
            base.display()
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md"
    );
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

#[test]
fn a_refused_build_leaves_no_published_executable() {
    let scratch = Scratch::new("withdrawn");
    let out = scratch.0.join("target/campaign-perf");
    fs::create_dir_all(&out).expect("made");
    for name in crate::building::NAMES {
        fs::write(out.join(name), b"earlier").expect("an earlier executable stands");
    }
    assert!(built(&scratch.0, Path::new("absent.md"), false).is_err());
    for name in crate::building::NAMES {
        assert!(!out.join(name).exists(), "{name}");
    }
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
fn unpublishing_removes_the_three_names_and_refuses_a_directory() {
    let scratch = Scratch::new("unpublish");
    for name in ["measure", "kestrike-tools"] {
        fs::write(scratch.0.join(name), b"x").expect("written");
    }
    unpublish(&scratch.0).expect("unpublished");
    assert!(!scratch.0.join("measure").exists() && !scratch.0.join("kestrike-tools").exists());
    fs::create_dir(scratch.0.join("driver")).expect("a directory stands");
    assert!(unpublish(&scratch.0).is_err_and(|refusal| refusal.contains("is a directory")));
}

#[test]
fn a_listing_longer_than_the_part_the_check_reads_is_read_whole() {
    let measure = "storage::device::spdk::hardware_tests::cell::measure::measure: test";
    let script = format!("seq 1 200000; echo '{measure}'");
    let (status, said) = bounded(
        Path::new("/bin/sh"),
        &["-c", &script],
        16 << 20,
        crate::building::RUN_LIMIT,
    )
    .expect("the listing is read");
    assert!(status.success(), "{status}");
    assert!(said.len() > 65536, "{}", said.len());
    assert_eq!(listed(&said), Ok(()));
}

#[test]
fn output_above_its_limit_is_drained_and_refused() {
    let limit = crate::building::RUN_LIMIT;
    let refusal = bounded(Path::new("/bin/sh"), &["-c", "seq 1 200000"], 65536, limit)
        .expect_err("the output passes its limit");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let exact = "head -c 65536 /dev/zero | tr '\\0' a";
    let refusal = bounded(Path::new("/bin/sh"), &["-c", exact], 65536, limit)
        .expect_err("output of the limit's length is refused");
    assert!(refusal.contains("reaches 65536 bytes"), "{refusal}");
    let under = "head -c 65535 /dev/zero | tr '\\0' a";
    let (status, said) = bounded(Path::new("/bin/sh"), &["-c", under], 65536, limit).expect("read");
    assert!(status.success() && said.len() == 65535);
}

#[test]
fn a_descendant_that_holds_the_output_open_ends_at_the_deadline() {
    let started = std::time::Instant::now();
    let refusal = bounded(
        Path::new("/bin/sh"),
        &["-c", "sleep 60 & exit 0"],
        65536,
        Duration::from_secs(1),
    )
    .expect_err("the open output is refused");
    assert!(refusal.contains("stayed open"), "{refusal}");
    assert!(started.elapsed() < Duration::from_secs(10));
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
