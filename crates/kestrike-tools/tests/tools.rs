//! Every case under `tests/` is a module of this one test executable: a file `<case>.rs`, or a directory
//! `<case>/` with a `mod.rs`. The generated `cases.rs` declares each case module and the constant `CASES`,
//! the entry names listed when the package was built.

include!(concat!(env!("OUT_DIR"), "/cases.rs"));

// The tools' entries reach `process::spawned`, which reads the library's `crt-static` flag, so the
// Linux test executable must match that flag.
#[cfg(target_os = "linux")]
const _: () = assert!(kestrike_tools::process::CRT_STATIC == cfg!(target_feature = "crt-static"));

/// `fixed` holds the C library's allocator to its first thresholds: a block of 128 KiB or more is
/// mapped from the kernel and returned to it when freed, and an arena's free top above 128 KiB is
/// trimmed.
///
/// The harness runs each case on a thread of its own and the allocator gives each thread an
/// arena. Left to itself, the allocator raises both thresholds once a case frees a mapped block, to
/// that block's size and up to 32 MiB, and from then on each arena serves blocks of that size and
/// keeps them when they are freed. On a host of many CPUs the executable then holds gigabytes of
/// freed memory. A case that starts a child with a `pre_exec` hook forks, as the stand-in writer
/// does, and a fork copies the page tables of all that memory while each other thread's page fault
/// waits, so the cases advance one fork at a time and a writer can pass its limit.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" fn fixed() {
    const FIRST: libc::c_int = 128 * 1024;
    // SAFETY: `mallopt` takes two integers and initializes the allocator where nothing has yet.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, FIRST);
        libc::mallopt(libc::M_TRIM_THRESHOLD, FIRST);
    }
}

// SAFETY: the C library calls each function of `.init_array` once, on the main thread, ahead of
// `main` and of every other thread. `fixed` ignores the arguments the C library passes.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[used]
#[unsafe(link_section = ".init_array")]
static FIXED: extern "C" fn() = fixed;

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
