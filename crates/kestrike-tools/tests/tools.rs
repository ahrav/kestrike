//! Every case under `tests/` is a module of this one test executable: a file `<case>.rs`, or a directory
//! `<case>/` with a `mod.rs`. The generated `cases.rs` declares each case module and the constant `CASES`,
//! the entry names listed when the package was built.

::core::include!(::core::concat!(::core::env!("OUT_DIR"), "/cases.rs"));

// The tools' entries reach `process::spawned`, which reads the library's `crt-static` flag, so the
// Linux test executable must match that flag.
#[cfg(target_os = "linux")]
const _: () = assert!(kestrike_tools::process::CRT_STATIC == cfg!(target_feature = "crt-static"));

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static FORKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const FORKS_A_TRIM: usize = 64;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const TRIM_THRESHOLD: libc::c_int = 128 << 10;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static THRESHOLD_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static HANDLER_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" fn trimmed_ahead_of_a_fork() {
    if FORKS
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .is_multiple_of(FORKS_A_TRIM)
    {
        // SAFETY: the prepare handler calls `malloc_trim` on the forking thread before the C
        // library takes the allocator's locks for the fork.
        unsafe { libc::malloc_trim(0) };
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn lean() {
    // SAFETY: `lean` runs on the main thread before `main`. The handler that `pthread_atfork`
    // keeps is a function of this executable, which lives as long as the process.
    let (set, registered) = unsafe {
        (
            libc::mallopt(libc::M_TRIM_THRESHOLD, TRIM_THRESHOLD),
            libc::pthread_atfork(Some(trimmed_ahead_of_a_fork), None, None),
        )
    };
    THRESHOLD_SET.store(set == 1, std::sync::atomic::Ordering::Relaxed);
    HANDLER_SET.store(registered == 0, std::sync::atomic::Ordering::Relaxed);
}

/// `arranged` starts the watcher of this process (`restart::watch`) and then, on glibc, makes
/// the allocator's settings of `lean`. The watcher starts first, through a fork that runs no
/// fork handler and takes no place in [`FORKS`].
#[cfg(target_os = "linux")]
extern "C" fn arranged() {
    restart::watch();
    #[cfg(target_env = "gnu")]
    lean();
}

// SAFETY: the C library calls each function of `.init_array` once, on the main thread, ahead of
// `main`, while the process holds that one thread, which the watcher's start requires.
// `arranged` ignores the arguments the C library passes.
#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static ARRANGED: extern "C" fn() = arranged;

/// `case_id` is the test id of the fn `name` of the module `module`, as `module_path!` writes it: the
/// path without the test executable's own name.
pub fn case_id(module: &str, name: &str) -> String {
    let (_, path) = module
        .split_once("::")
        .expect("a case module lies under the test executable");
    format!("{path}::{name}")
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// The test applies the build script's case filters to `tests/` at run time and compares the names with
/// `CASES`, so the test fails if the build script missed a case.
#[test]
fn every_entry_of_tests_is_a_case() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut entries: Vec<String> = std::fs::read_dir(&tests)
        .expect("tests/ lists")
        .filter_map(|entry| {
            let entry = entry.expect("tests/ lists");
            let name = entry.file_name();
            let bytes = name.as_encoded_bytes();
            let checked = !bytes.starts_with(b".")
                && bytes != b"tools.rs"
                && (bytes.ends_with(b".rs")
                    || match std::fs::metadata(entry.path()) {
                        Ok(to) => to.is_dir(),
                        Err(error) => {
                            assert!(
                                matches!(
                                    error.kind(),
                                    std::io::ErrorKind::NotFound
                                        | std::io::ErrorKind::NotADirectory
                                ),
                                "{}: {error}",
                                entry.path().display()
                            );
                            false
                        }
                    });
            checked.then(|| {
                name.into_string()
                    .expect("each case of tests/ is named in UTF-8")
            })
        })
        .collect();
    entries.sort_unstable();
    assert_eq!(
        entries,
        CASES,
        "the build listed {CASES:?} in {}",
        tests.display()
    );
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_freed_block_leaves_the_mmap_threshold_and_a_fork_returns_freed_chunks() {
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;
    use std::sync::atomic::Ordering;

    const OWN: &str = "KESTRIKE_TOOLS_LEAN_PROCESS";
    const CASE: &str = "a_freed_block_leaves_the_mmap_threshold_and_a_fork_returns_freed_chunks";
    assert!(
        THRESHOLD_SET.load(Ordering::Relaxed) && HANDLER_SET.load(Ordering::Relaxed),
        "`mallopt` took the trim threshold and `pthread_atfork` took the handler"
    );
    if restart::started_again(OWN).is_none() {
        let mut own = Command::new(std::env::current_exe().expect("the test executable"));
        own.args(["--exact", CASE, "--nocapture", "--test-threads", "1"]);
        for (name, _) in std::env::vars_os() {
            let bytes = name.as_encoded_bytes();
            if bytes == b"GLIBC_TUNABLES" || bytes.starts_with(b"MALLOC_") {
                own.env_remove(&name);
            }
        }
        let start = restart::Start::of(&mut own, OWN);
        let run = restart::bounded(own, std::time::Duration::from_secs(60));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            start.taken(),
            "the restarted process left its token: {shown}"
        );
        assert_eq!(run.status.code(), Some(0), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        return;
    }
    // SAFETY: `mallinfo` reads the allocator's counters and returns them by value.
    let mapped = || unsafe { libc::mallinfo() }.hblks;
    let before = mapped();
    drop(std::hint::black_box(vec![1u8; 8 << 20]));
    let block = std::hint::black_box(vec![1u8; 1 << 20]);
    assert_eq!(
        mapped(),
        before + 1,
        "behind the free of a block of 8 MiB, a block of 1 MiB is mapped by itself"
    );
    drop(block);

    let resident = || {
        use std::io::Read as _;
        let mut bytes = [0u8; 4096];
        let mut maps = std::fs::File::open("/proc/self/smaps_rollup").expect("the rollup opens");
        let mut held = 0;
        loop {
            let read = maps.read(&mut bytes[held..]).expect("the rollup reads");
            if read == 0 {
                break;
            }
            held += read;
        }
        assert!(
            held < bytes.len(),
            "the rollup fills the case's {} bytes, so its end is unread",
            bytes.len()
        );
        let text = std::str::from_utf8(&bytes[..held]).expect("the rollup is UTF-8");
        let line = text.lines().find_map(|line| line.strip_prefix("Rss:"));
        let kilobytes = line.and_then(|line| line.trim().strip_suffix(" kB"));
        kilobytes
            .and_then(|kilobytes| kilobytes.parse::<usize>().ok())
            .expect("the rollup holds the resident memory in kB")
    };
    let base = resident();
    let run = std::hint::black_box((0..128).map(|_| vec![1u8; 64 << 10]).collect::<Vec<_>>());
    let grown = resident();
    drop(run);
    let freed = resident();
    assert!(
        grown.saturating_sub(base) >= 6 << 10 && freed.saturating_sub(base) < 2 << 10,
        "8 MiB of chunks at the top of the heap: {base} kB resident before them, {grown} kB \
         with them and {freed} kB behind their free, with no start between"
    );

    let start = || {
        let mut start = Command::new("/bin/sh");
        start.args(["-c", ":"]);
        // SAFETY: the `pre_exec` hook only returns `Ok(())`.
        unsafe { start.pre_exec(|| Ok(())) };
        let ended = start.status().expect("the shell starts");
        assert!(ended.success(), "{ended}");
    };
    start();
    let mut chunks: Vec<Vec<u8>> =
        std::hint::black_box((0..1024).map(|_| vec![1u8; 64 << 10]).collect());
    let kept = chunks.pop();
    drop(chunks);
    let held = resident();
    for _ in 0..63 {
        start();
    }
    let still = resident();
    assert!(
        held.saturating_sub(still) < 32 << 10,
        "64 MiB of chunks freed below a kept one: {held} kB resident behind the process's \
         first start behind a hook and {still} kB behind 63 more"
    );
    start();
    let left = resident();
    assert!(
        still.saturating_sub(left) >= 32 << 10,
        "64 MiB of chunks freed below a kept one: {still} kB resident before the process's \
         65th start behind a hook and {left} kB behind it"
    );
    drop(kept);
}
