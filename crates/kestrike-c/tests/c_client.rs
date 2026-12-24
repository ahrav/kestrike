//! The C program of the hosted client's exercise and its reload host build
//! from the one header, load, refuse their words and reach the library's
//! start.
//!
//! The target is the two programs' build: it compiles `native/c_client.c`
//! and `native/c_reload.c` with the host's `cc` as C11, pedantic and with
//! warnings as errors, against `include/kestrike.h`, and places each beside
//! the library [`shipped::library`] builds, with the run path `$ORIGIN`.
//! The service is linked against that library; the reload host names none
//! and loads it through `dlopen`.
//!
//! No case starts a runtime. The cases hold what a process shows without
//! one: a refused command line ends at status 2 with the usage line and
//! leaves the state directory as it stood; a whole command line whose
//! mappings file does not stand reaches `kestrike_start`, which answers
//! with the header's number for the mappings ahead of any native step, so
//! the words' record passed every check a start makes of it; the key file
//! is refused in each state of its rule that a case can arrange; `stop`
//! judges the `end` record its words leave and the host's own count; and
//! each value the programs state again in C stands in its Rust source as
//! the line the C line follows. The service's loop, its steps and its
//! threads run against a started runtime alone, on the lab's host pair.
//!
//! The cases need `cc`, `readelf` and the native install, and a checkout
//! that no other user can write, with the directories above it: the
//! programs hold a key file and a state directory to that rule. They have
//! no skip. The start's answer also needs a CPU below the native
//! environment's limit on a core's number for the polling thread, as the
//! `header` target's first program does.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

#[expect(
    dead_code,
    reason = "the target places each program beside the library and runs it there, so the helper's own run of a program stays unused"
)]
mod shipped;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Output};
use std::sync::OnceLock;

/// The words each program compiles and links under: C11, pedantic, each
/// warning an error, optimized as the pair's build is, and a run path of
/// the directory of the program's own file.
const BUILD: [&str; 7] = [
    "-std=c11",
    "-pedantic",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-O2",
    "-Wl,-rpath,$ORIGIN",
];

/// Compiles `native/<name>.c` against the header with `link`'s words and
/// places the program beside the shipped library, under `name`. The
/// compiler writes a name of this process's own, which one rename then puts
/// in place, so a test process that runs the program meanwhile keeps the
/// file it started.
fn built(name: &str, link: &[&str]) -> PathBuf {
    let library = shipped::library();
    let directory = library.parent().expect("the library has a directory");
    let (staged, placed) = (
        directory.join(format!("{name}.{}", process::id())),
        directory.join(name),
    );
    let mut compile = Command::new("cc");
    compile
        .args(BUILD)
        .arg("-I")
        .arg(shipped::crate_dir().join("include"));
    compile.arg(shipped::crate_dir().join(format!("native/{name}.c")));
    shipped::output(
        compile
            .arg("-o")
            .arg(&staged)
            .arg("-L")
            .arg(directory)
            .args(link),
    );
    fs::rename(&staged, &placed).expect("the program is put in place");
    placed
}

/// The service, linked against the shipped library and built once for the
/// test process.
fn client() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| built("c_client", &["-lkestrike_c", "-pthread"]))
}

/// The reload host, which names no library at link time, built once for
/// the test process.
fn reload() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| built("c_reload", &["-ldl"]))
}

/// What `program` did with `words`, started with an empty environment, so
/// with no library path but its own run path and no notify socket: its
/// status, its standard output and its error stream.
fn ran(program: &Path, words: &[String]) -> (Option<i32>, String, String) {
    let run = Command::new(program).args(words).env_clear().output();
    let run: Output = run.unwrap_or_else(|error| panic!("{program:?} did not start: {error}"));
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (run.status.code(), text(&run.stdout), text(&run.stderr))
}

/// The names `directory` holds.
fn entries(directory: &Path) -> Vec<String> {
    let listed = fs::read_dir(directory).expect("the directory is listed");
    let name = |entry: std::io::Result<fs::DirEntry>| entry.expect("an entry is read").file_name();
    listed
        .map(|entry| name(entry).to_string_lossy().into_owned())
        .collect()
}

/// A whole command line of `serve`, with the three paths a scene gives in
/// the places of `STATE`, `MAPPINGS` and `KEY`: the values of the `header`
/// target's first program, whose record passes every check a start makes
/// ahead of a native step.
const WORDS: &str = "serve --state STATE --mappings MAPPINGS --peer 10.0.2.7:9000 --shard 1 --principal 7 --endpoint 1 --key-file KEY --slots 64 --idle-sleep-us 0 --pool read-response:1x16384 --pool packet-receive:1024x16384 --pool packet-header:508x4096 --page 2M --node 0 --reserve 600 --descriptors 256 --batch 8 --port 9000 --hugepage-dir /dev/hugepages --engine-bytes 67108864 --recovery-ms 30000 --teardown-ms 60000 --no-iommu refused";

/// A directory of a case's own with what a start's words name in it: a
/// state directory, a key file of principal 7 that is closed to its group
/// and to others, and a mappings file that does not stand.
struct Scene {
    own: PathBuf,
    state: PathBuf,
    key: PathBuf,
}

impl Scene {
    fn made() -> Self {
        let own = shipped::own_dir("c_client");
        let (state, key) = (own.join("state"), own.join("key"));
        fs::create_dir(&state).expect("the state directory is made");
        keyed(&key, &format!("7={}\n", "5a".repeat(32)), 0o600);
        Self { own, state, key }
    }

    /// [`WORDS`] with `key` as the key file.
    fn words(&self, key: &Path) -> Vec<String> {
        let path = |path: &Path| path.to_str().expect("the path is text").to_owned();
        let named = |word: &str| match word {
            "STATE" => path(&self.state),
            "MAPPINGS" => path(&self.own.join("bind/mappings")),
            "KEY" => path(key),
            word => word.to_owned(),
        };
        WORDS.split(' ').map(named).collect()
    }

    /// The case's directory goes once its checks passed.
    fn removed(self) {
        fs::remove_dir_all(&self.own).expect("the case's directory is removed");
    }
}

/// Writes `text` as a key file at `path` with `mode`.
fn keyed(path: &Path, text: &str, mode: u32) {
    fs::write(path, text).expect("the key file is written");
    let mode = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, mode).expect("the key file's mode is set");
}

/// The number the header states for `name`, as its one `#define` line
/// gives it.
fn header_number(name: &str) -> String {
    let header = shipped::crate_dir().join("include/kestrike.h");
    let header = fs::read_to_string(header).expect("the header is read");
    let define = format!("#define {name} ");
    let mut numbers = header.lines().filter_map(|line| line.strip_prefix(&define));
    match (numbers.next(), numbers.next()) {
        (Some(number), None) => number.trim().to_owned(),
        _ => panic!("the header defines {name} on no line or on several"),
    }
}

/// The values the programs state again in C, one a line: the Rust source
/// that declares the value, below the cache crate's `src`, its declaration
/// there, the C source below this crate's `native`, and the line of it
/// that follows the declaration, with ` :: ` between the four. The
/// pairing is the table's own: a case reads text and evaluates no
/// expression of either language. The rows: the members of the record that
/// the hosted client's program writes from constants of its own, the key
/// file's bound, the constants of the channel and of the exercise's
/// objects, and the content generator's four lines.
const STATED: &str = "\
native/hosted.rs :: const WINDOW: u32 = 4; :: c_words.h :: #define WINDOW 4
native/hosted.rs :: const UPLOAD_RETRY_US: u64 = FetchConfig::DEFAULT_RETRY_US; :: c_words.h :: #define UPLOAD_RETRY_US KESTRIKE_FETCH_RETRY_US_DEFAULT
native/hosted.rs :: const UPLOAD_ATTEMPTS: u32 = 20; :: c_words.h :: #define UPLOAD_ATTEMPTS 20
native/hosted.rs :: const BOOTSTRAP_RETRY_US: u64 = 5_000; :: c_words.h :: #define BOOTSTRAP_RETRY_US 5000
net/session.rs :: pub const CONFIRM_REPEATS: u32 = 2; :: c_words.h :: #define CONFIRM_REPEATS 2
native/hosted.rs :: const BOOTSTRAP_ATTEMPTS: u32 = CONFIRM_REPEATS + 2; :: c_words.h :: #define BOOTSTRAP_ATTEMPTS (CONFIRM_REPEATS + 2)
native/hosted.rs :: const BACKOFF_CEILING_US: u64 = 4 * (BOOTSTRAP_ATTEMPTS as u64 + 1) * BOOTSTRAP_RETRY_US; :: c_words.h :: #define BACKOFF_CEILING_US (4 * (BOOTSTRAP_ATTEMPTS + 1) * BOOTSTRAP_RETRY_US)
native/hosted.rs :: const SILENCE_FLOOR_US: u64 = UPLOAD_RETRY_US; :: c_words.h :: #define SILENCE_FLOOR_US UPLOAD_RETRY_US
net/driver/mod.rs :: pub(crate) const INVALIDATED_INBOX: u32 = 64; :: c_words.h :: #define INVALIDATED_INBOX 64
host/keys.rs :: pub const EPOCH: u32 = 1; :: c_words.h :: #define EPOCH 1
host/config.rs :: pub const FILE_BYTES: u64 = 64 << 10; :: c_words.h :: #define FILE_BYTES (64 << 10)
native/hosted/words.rs :: pub(crate) const ENTRIES: u32 = 8; :: c_words.h :: #define ENTRIES 8
native/hosted/words.rs :: pub(crate) const METADATA: u32 = 48; :: c_words.h :: #define METADATA 48
native/hosted/words.rs :: pub(crate) const BODY_CAP: u32 = 1 << 18; :: c_words.h :: #define BODY_CAP (1 << 18)
native/hosted/words.rs :: const FILL: [u32; 4] = [8_192, 15_743, 200_000, 241_011]; :: c_client.c :: static const uint32_t FILL[4] = { 8192, 15743, 200000, 241011 };
native/hosted/words.rs :: const PUT: u32 = 30_000; :: c_client.c :: #define PUT 30000
native/hosted/words.rs :: const PUT_FIRST: u8 = 100; :: c_client.c :: #define PUT_FIRST 100
native/hosted/words.rs :: const PUT_LAST: u8 = ABSENT - 1; :: c_client.c :: #define PUT_LAST (ABSENT - 1)
native/hosted/words.rs :: const ABSENT: u8 = 255; :: c_client.c :: #define ABSENT 255
native/hosted/words.rs :: const TTL_MS: u32 = 3_600_000; :: c_client.c :: #define TTL_MS 3600000
native/hosted/words.rs :: const VERSION: u64 = 1; :: c_client.c :: #define VERSION 1
native/hosted/words.rs :: const AGAIN: Duration = Duration::from_millis(1); :: c_client.c :: #define AGAIN_US 1000
native/hosted/words.rs :: pub(crate) const SOCKET: &str = \"requests\"; :: c_client.c :: #define SOCKET \"requests\"
native/containment.rs :: pub const FRAME: usize = 4096; :: c_client.c :: #define FRAME 4096
native/hosted.rs :: const TOLD: Duration = Duration::from_secs(2); :: c_client.c :: #define TOLD_MS 2000
native/hosted.rs :: const TURN: Duration = Duration::from_millis(50); :: c_client.c :: #define TURN_MS 50
soak/mod.rs :: let mut state = (u64::from(n) << 32 | u64::from(generation)) ^ 0x9E37_79B9_7F4A_7C15; :: c_client.c :: uint64_t stream = ((uint64_t)object.number << 32 | object.generation) ^ UINT64_C(0x9E3779B97F4A7C15);
soak/mod.rs :: state ^= state << 13; :: c_client.c :: *state ^= *state << 13;
soak/mod.rs :: state ^= state >> 7; :: c_client.c :: *state ^= *state >> 7;
soak/mod.rs :: state ^= state << 17; :: c_client.c :: *state ^= *state << 17;
";

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod program {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{
        STATED, Scene, client, entries, header_number, keyed, ran, reload, shipped, symlink,
    };

    /// Both programs compile as C11 with warnings as errors against the one
    /// header and stand beside the shipped library with the run path
    /// `$ORIGIN`. The service needs that library, by its bare file name,
    /// and the reload host needs none. The service loads: started with no
    /// word, it reaches its own refusal, which a process whose library the
    /// loader did not find never does.
    #[test]
    fn the_programs_build_from_the_one_header_and_stand_beside_the_library_they_load() {
        for (program, needed) in [(client(), 1), (reload(), 0)] {
            assert_eq!(program.parent(), shipped::library().parent());
            let mut read = Command::new("readelf");
            let dynamic = shipped::output(read.arg("-d").arg(program).env("LC_ALL", "C"));
            let entry = |tag: &str, value: &str| {
                let named = |line: &&str| line.contains(tag) && line.contains(value);
                dynamic.lines().filter(named).count()
            };
            assert_eq!(entry("PATH)", "[$ORIGIN]"), 1, "the run path of: {dynamic}");
            let needs = entry("(NEEDED)", "[libkestrike_c.so]");
            assert_eq!(needs, needed, "the library in: {dynamic}");
        }
        assert_eq!(ran(client(), &[]).0, Some(2));
    }

    /// A line either program refuses ends it at status 2 with its usage
    /// line on the error stream, nothing on standard output and the state
    /// directory as it stood, with no start attempted: a first word that
    /// names no step, alone and ahead of a whole line's words, a word
    /// outside the table, a word left out, a word with no value, a word
    /// given twice, words behind `--`, and a `stop` with no words behind
    /// `--` or with a state directory that is no absolute path. Each line
    /// of `serve` is a whole line with that one defect, and the whole line
    /// reaches the start, which answers at status 1: a program that let
    /// the defect through would end there.
    #[test]
    fn a_refused_line_ends_at_status_2_with_the_usage_line_and_no_effect() {
        let scene = Scene::made();
        let whole = scene.words(&scene.key);
        let with = |more: &str| {
            let more = more.split(' ').map(str::to_owned);
            whole.iter().cloned().chain(more).collect::<Vec<_>>()
        };
        let shard = whole.iter().position(|word| word == "--shard");
        let shard = shard.expect("the whole line names its shard");
        let without = [&whole[..shard], &whole[shard + 2..]].concat();
        let unnamed = [&["nonsense".to_owned()], &whole[1..]].concat();
        let state = scene.state.to_str().expect("the path is text");
        let lines = [
            vec!["nonsense".to_owned()],
            unnamed,
            with("--verbose 1"),
            without,
            with("--shard"),
            with("--shard 2"),
            with("-- true"),
        ];
        let stops = [
            format!("stop --state {state}"),
            format!("stop --state {state} --"),
            "stop --state state -- true".to_owned(),
        ];
        let stops = stops.map(|line| line.split(' ').map(str::to_owned).collect::<Vec<_>>());
        let refused = |program: &Path, name: &str, line: &Vec<String>| {
            let (status, out, err) = ran(program, line);
            let usage = format!("usage: {name} serve --state <dir> --mappings ");
            assert!(err.starts_with(&usage), "{name} {line:?}: {err}");
            assert_eq!((status, out.as_str()), (Some(2), ""), "{name} {line:?}");
            assert_eq!(entries(&scene.state), [""; 0], "{name} {line:?}");
        };
        for line in &lines {
            refused(client(), "c_client", line);
            refused(reload(), "c_reload", line);
        }
        for line in &stops {
            refused(client(), "c_client", line);
        }
        scene.removed();
    }

    /// A whole command line whose mappings file does not stand reaches the
    /// library's start, which answers with the header's number for the
    /// mappings ahead of any native step: the record the words build passed
    /// every check a start makes of it. The service says that number on the
    /// error stream, ends at 1 and leaves no record and no socket. The
    /// reload host reads the number through its first load and again
    /// through its second, and asks no stop.
    #[test]
    fn a_whole_line_reaches_the_start_which_answers_for_mappings_that_do_not_stand() {
        let scene = Scene::made();
        let words = scene.words(&scene.key);
        let mappings = header_number("KESTRIKE_START_CONFIG_MAPPINGS");
        let said = format!("c_client: the start returned {mappings}\n");
        assert_eq!(ran(client(), &words), (Some(1), String::new(), said));
        assert_eq!(entries(&scene.state), [""; 0]);
        let line =
            format!("RELOAD first={mappings} reload=ok second={mappings} stop=none held=none\n");
        assert_eq!(ran(reload(), &words), (Some(1), line, String::new()));
        scene.removed();
    }

    /// The key file is held to its rule ahead of any effect: each state
    /// below ends the reload host at 1 with the rule's reason and no start
    /// asked, where the same line with the scene's own key file reaches the
    /// start. The states: a file open to its group, a directory above the
    /// file that its group can write, a link above the file, a link at the
    /// file's own name, a path of a proc file system, another principal's
    /// line, a second line, and a key of 62 digits. The two owners' clauses
    /// take a second user, which no case has: another user's file, and an
    /// owner that reads as the kernel's overflow user ID.
    #[test]
    fn the_key_file_is_refused_in_each_state_of_its_rule_ahead_of_any_start() {
        let scene = Scene::made();
        let at = |name: &str| scene.own.join(name);
        let key = format!("7={}\n", "5a".repeat(32));
        keyed(&at("open"), &key, 0o640);
        fs::create_dir(at("wide")).expect("the directory is made");
        keyed(&at("wide/key"), &key, 0o600);
        fs::set_permissions(at("wide"), fs::Permissions::from_mode(0o770)).expect("its mode");
        keyed(&at("state/key"), &key, 0o600);
        symlink(&scene.state, at("linked")).expect("the link above the file is made");
        symlink(&scene.key, at("link")).expect("the link at the file's name is made");
        keyed(&at("other"), &format!("8={}\n", "5a".repeat(32)), 0o600);
        keyed(&at("two"), &format!("{key}{key}"), 0o600);
        keyed(&at("short"), &format!("7={}\n", "5a".repeat(31)), 0o600);
        let mode = "a mode of its path is open to another user";
        let link = "an entry of its path does not stand, or is a link or of another kind";
        let line = "it does not hold the one line of the words' principal";
        let states = [
            (at("open"), mode),
            (at("wide/key"), mode),
            (at("linked/key"), link),
            (at("link"), link),
            (
                PathBuf::from("/proc/self/status"),
                "its path reads a proc file system",
            ),
            (at("other"), line),
            (at("two"), line),
            (at("short"), line),
        ];
        for (path, reason) in states {
            let said = format!("c_reload: --key-file: {reason}\n");
            let run = ran(reload(), &scene.words(&path));
            assert_eq!(run, (Some(1), String::new(), said), "{path:?}");
        }
        fs::remove_file(at("state/key")).expect("the key in the state directory goes");
        scene.removed();
    }

    /// Each value of [`STATED`] stands once in its Rust source, as the
    /// whole line the table states, and once in its C source, as the whole
    /// line that follows it: a declaration that changes fails here until
    /// the C line and the table move with it.
    #[test]
    fn each_value_the_programs_state_again_stands_once_in_its_rust_source_and_once_in_c() {
        let stands = |path: PathBuf, line: &str| {
            let text = fs::read_to_string(&path);
            let text = text.unwrap_or_else(|error| panic!("{path:?}: {error}"));
            text.lines().filter(|held| held.trim() == line).count()
        };
        for row in STATED.lines() {
            let parts: Vec<&str> = row.split(" :: ").collect();
            let [rust, declared, c, follows] = parts[..] else {
                panic!("`{row}` holds no four parts");
            };
            let declaring = shipped::crate_dir().join("../kestrike/src").join(rust);
            assert_eq!(stands(declaring, declared), 1, "`{declared}` in {rust}");
            let stating = shipped::crate_dir().join("native").join(c);
            assert_eq!(stands(stating, follows), 1, "`{follows}` in {c}");
        }
    }

    /// `stop` runs its words as a child and judges what they leave. It
    /// ends at 0 only where the words ended at 0, no `end` record stood
    /// ahead of them, the record behind them ends with the verdict
    /// `ok=true`, and the host's free hugepages, which the case reads from
    /// the kernel's own file, are the record's first count. Each other
    /// state ends at 1 with its reason: words that end at 3, a record that
    /// stood ahead of the words, a verdict of `false`, a record cut ahead
    /// of its last line feed, a first count of one page more than the
    /// host's, and no record.
    #[test]
    fn stop_runs_its_words_and_judges_the_end_record_they_leave_by_the_host_s_count() {
        let scene = Scene::made();
        let (state, end) = (scene.state.to_str().expect("text"), scene.state.join("end"));
        let pools = Path::new("/sys/kernel/mm/hugepages");
        let pool = entries(pools)
            .into_iter()
            .min()
            .expect("the host has a hugepage pool");
        let size = pool.strip_prefix("hugepages-").expect("a pool's name");
        let free = fs::read_to_string(pools.join(&pool).join("free_hugepages"));
        let free: u64 = free
            .expect("the pool's count")
            .trim()
            .parse()
            .expect("a number");
        let record = |first: u64, verdict: &str| {
            format!("format=1\nword=serve\nfirst={size}:{first}\nsecond={size}:0\nok={verdict}")
        };
        let stop = |script: &str| {
            let words = ["stop", "--state", state, "--", "/bin/sh", "-c", script];
            let (status, _, err) = ran(client(), &words.map(str::to_owned));
            let _ = fs::remove_file(&end);
            (status, err)
        };
        let leaves = |record: String| format!("printf '%s' '{record}' > '{state}/end'");
        let failed = |reason: &str| (Some(1), format!("c_client: {reason}\n"));
        let freed = stop(&leaves(record(free, "true\n")));
        assert_eq!(freed, (Some(0), String::new()));
        let unrun = failed("the stop's words did not run to an exit at 0");
        assert_eq!(stop("exit 3"), unrun);
        fs::write(&end, record(free, "true\n")).expect("a record stands");
        let stood = "an end record stood ahead of the stop's words: no served start was up";
        assert_eq!(stop("true"), failed(stood));
        let unfreed = failed("the end record reads no stop that freed");
        assert_eq!(stop(&leaves(record(free, "false\n"))), unfreed);
        assert_eq!(stop(&leaves(record(free, "true"))), unfreed);
        let other = "the host's free hugepages are not the count ahead of the start: ";
        let other = failed(&format!("{other}{size}:{free}"));
        assert_eq!(stop(&leaves(record(free + 1, "true\n"))), other);
        let none = failed("the state directory holds no whole end record");
        assert_eq!(stop("true"), none);
        scene.removed();
    }
}
