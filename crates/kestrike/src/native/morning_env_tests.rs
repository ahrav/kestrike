use std::path::Path;
use std::time::Duration;

use super::env::{EnvConfig, Environment};

const ROWS: [&str; 3] = [
    "native::morning_env_tests::morning_env_no_free_hugepage",
    "native::morning_env_tests::morning_env_no_hugepage_mount",
    "native::morning_env_tests::morning_env_cpu_past_the_bound",
];

fn row(at: usize, what: &str, core: u32, dir: &Path) {
    crate::exact_child::run(ROWS[at], Duration::from_secs(60), || {
        let config = EnvConfig {
            core,
            hugepage_dir: dir,
            allowed: &[],
        };
        let mut log = String::new();
        let ended = Environment::initialize_held(&config, &mut log).map(drop);
        crate::native::morning_env_tests::morning_row(&format!(
            "ROW|environment|{what}|environment: {ended:?}|native log: {}",
            log.trim_end().replace('\n', " // ")
        ));
    });
}

#[test]
fn morning_env_no_free_hugepage() {
    row(0, "no free hugepage", 3, Path::new("/dev/hugepages"));
}

#[test]
fn morning_env_no_hugepage_mount() {
    row(
        1,
        "no hugetlbfs at the named directory",
        3,
        &crate::bind::fixture::temp_base(),
    );
}

#[test]
fn morning_env_cpu_past_the_bound() {
    row(2, "the thread on CPU 128", 128, Path::new("/dev/hugepages"));
}

/// Appends `line` to the file that `MORNING_OUT` names, and prints it where the variable is not set.
pub(crate) fn morning_row(line: &str) {
    use std::io::Write;
    let Some(path) = std::env::var_os("MORNING_OUT") else {
        println!("{line}");
        return;
    };
    let file = std::fs::File::options()
        .append(true)
        .create(true)
        .open(path);
    writeln!(file.unwrap(), "{line}").unwrap();
}

/// Runs `body` with the process's soft limit on open files at `more` above the descriptors it holds now. The limit
/// is the process's, so the caller's test runs alone in its process.
pub(crate) fn within_files<T>(more: u64, body: impl FnOnce() -> T) -> T {
    let held = std::fs::read_dir("/proc/self/fd").unwrap().count() as u64 - 1;
    let set = |soft: Option<u64>| {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is a live record that the first call fills and the second reads.
        unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
            let before = limit.rlim_cur;
            limit.rlim_cur = soft.unwrap_or(limit.rlim_max);
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
            before
        }
    };
    let before = set(Some(held + more));
    let ended = body();
    set(Some(before));
    ended
}
