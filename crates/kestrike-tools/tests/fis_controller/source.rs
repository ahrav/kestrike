//! The tests scan each file of [`CHECKS_AND_BOUNDS`] after [`code`] blanks its comments and literals,
//! for the spellings of [`EFFECTS`] and [`FILE_READS`]. One test scans `seam.rs`, `system.rs` and
//! `run.rs` the same way for the close of a launch's log.

use std::fs;
use std::path::PathBuf;

use kestrike_tools::rust_text::code;

use crate::fis_support::tree;

/// The names through which Rust code starts a process, reads a clock, opens a socket, writes a file or
/// a stream, reads the environment, or escapes the compiler's checks.
const EFFECTS: [&str; 21] = [
    "std::process",
    "Command",
    "std::time",
    "Instant",
    "SystemTime",
    "std::net",
    "TcpStream",
    "UdpSocket",
    "print!",
    "println!",
    "eprint",
    "stdout",
    "stderr",
    "libc::",
    "unsafe",
    "std::thread",
    "File::create",
    "OpenOptions",
    "fs::write",
    "std::env",
    "env::var",
];

/// The names through which Rust code opens or reads a file.
const FILE_READS: [&str; 3] = ["File::open", "fs::read", "read_to_"];

const CHECKS_AND_BOUNDS: [&str; 8] = [
    "arguments.rs",
    "bounds.rs",
    "constants.rs",
    "error.rs",
    "lane_role.rs",
    "operator.rs",
    "profiles.rs",
    "seconds.rs",
];

/// `sources` pairs each file name of [`CHECKS_AND_BOUNDS`] with its source after [`code`] blanks
/// comments and literals. `sources` panics if a listed path does not resolve to a regular file.
fn sources() -> Vec<(&'static str, String)> {
    let directory: PathBuf = tree().join("crates/kestrike-tools/src/fis_controller");
    CHECKS_AND_BOUNDS
        .into_iter()
        .map(|name| {
            let path = directory.join(name);
            assert!(path.is_file(), "{} stands", path.display());
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            (name, code(&text))
        })
        .collect()
}

/// The names of `names` that `text` holds.
fn named<'a>(text: &str, names: &[&'a str]) -> Vec<&'a str> {
    names
        .iter()
        .copied()
        .filter(|name| text.contains(name))
        .collect()
}

/// Any [`EFFECTS`] match in the code of a file in [`CHECKS_AND_BOUNDS`] fails the test. The appended
/// snippets serve as positive controls for process and file-write matches.
#[test]
fn the_module_names_no_process_clock_socket_or_output() {
    let sources = sources();
    for (name, text) in &sources {
        assert_eq!(named(text, &EFFECTS), Vec::<&str>::new(), "{name}");
    }
    let (_, first) = &sources[0];
    let planted = code(&format!("{first}\nuse std::process::Command;\n"));
    assert_eq!(
        named(&planted, &EFFECTS),
        ["std::process", "Command"],
        "the scan finds a planted process start"
    );
    let planted = code(&format!("{first}\nlet _ = std::fs::write(path, bytes);\n"));
    assert_eq!(
        named(&planted, &EFFECTS),
        ["fs::write"],
        "the scan finds a planted file write"
    );
}

/// Among [`CHECKS_AND_BOUNDS`], only `lane_role.rs` matches [`FILE_READS`] after [`code`] blanks
/// comments and literals.
#[test]
fn the_lane_close_is_the_one_file_that_reads_a_file() {
    let readers: Vec<&str> = sources()
        .into_iter()
        .filter(|(_, text)| !named(text, &FILE_READS).is_empty())
        .map(|(name, _)| name)
        .collect();
    assert_eq!(readers, ["lane_role.rs"]);
}

/// The code of `name` under `src/fis_controller`, comments and literals blanked by [`code`], with
/// each run of whitespace as one space.
fn squeezed(name: &str) -> String {
    let path = tree()
        .join("crates/kestrike-tools/src/fis_controller")
        .join(name);
    let text =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    code(&text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `seam.rs` imports `close` from `crate::fixtures` and defines no `close` of its own, the body of
/// `Seam::close_log` is `close(log)` alone, and `system.rs`, which holds the production seam,
/// names `close_log` nowhere. The launch in `run.rs` passes its log to `seam.close_log` once. The
/// appended snippet is the positive control for the scan of `system.rs`.
#[test]
fn the_seam_s_own_close_of_a_log_is_the_crate_s_close_and_the_real_seam_keeps_it() {
    const DEFAULT: &str = "fn close_log(&mut self, log: File) -> io::Result<()> { close(log) }";
    let seam = squeezed("seam.rs");
    assert_eq!(seam.matches(DEFAULT).count(), 1, "{seam}");
    assert_eq!(seam.matches("fn close_log").count(), 1);
    assert_eq!(seam.matches("use crate::fixtures::close;").count(), 1);
    assert_eq!(seam.matches("fn close(").count(), 0);
    assert_eq!(seam.matches("close(").count(), 1, "one call of `close`");
    let system = squeezed("system.rs");
    assert!(system.contains("impl Seam for Real"), "{system}");
    assert_eq!(system.matches("close_log").count(), 0);
    let planted = format!("{system} fn close_log(&mut self, log: File) {{}}");
    assert_eq!(planted.matches("close_log").count(), 1);
    let run = squeezed("run.rs");
    assert_eq!(run.matches("seam.close_log(log)").count(), 1);
    assert_eq!(run.matches("close_log").count(), 1);
}
