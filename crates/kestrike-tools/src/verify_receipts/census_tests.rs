//! Each case runs the census with a script that `/bin/sh` runs in the supervisor's place. A case
//! that changes a signal's action, sends the verifier a signal or ends it runs the census in this
//! test executable started again as [`role_of_a_census`], so the other cases of the executable
//! keep their dispositions.

use std::fs::{self, File};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::Mode;
use rustix::process::{geteuid, umask};

use super::census::{CENSUS, judged, staged};
use super::starts::{AT_CLOSE, Starts};
use super::starts_tests::stand_in;
use crate::json;
use crate::paths::tests::{Scratch, names_in};
use crate::process::{self, SIGNALS};

const SHOWN: &str = "Crash: bash scripts/tool.sh classify-atomics check";

const WORDS: &str = "printf '%s\\n' \"$@\" > \"$0.words\"\n";

/// A stand-in that keeps the supervisor's contract with its requester: it starts a tool, blocks
/// in `cat` until the write end of its standard input closes, then kills and reaps the tool,
/// writes `<script>.closed` and ends as a stopped start. It ignores SIGPIPE, so it reaches that
/// write when its requester has ended and reads neither of its streams.
const SUPERVISES: &str = "trap '' PIPE\n\
    sleep 600 > /dev/null 2>&1 &\n\
    echo $! > \"$0.tool\"\n\
    echo $$ > \"$0.ready\"\n\
    cat > /dev/null\n\
    kill -KILL $!\n\
    wait $!\n\
    echo closed > \"$0.closed\"\n\
    echo 'bounded-start: standard input closed' >&2\n\
    exit 125\n";

const EMPTY: &str = "echo '{\"refusals\": [], \"reported\": []}'\n";

/// `census` judges a catalog of one record that fails the shape check against an inventory, with
/// `root` as the directory under which the census stages, and
/// returns each refusal as `<code> <record> <reason>` with the reported value, or the fault.
fn census(starts: &Starts, root: &Path) -> Result<(Vec<String>, String), String> {
    marked_census(starts, root).map_err(|(fault, _)| fault)
}

/// `marked_census` is [`census`] with the fault's mark of a refused reservation beside its
/// text.
fn marked_census(starts: &Starts, root: &Path) -> Result<(Vec<String>, String), (String, bool)> {
    let catalog = json::parse(r#"{"baseline": 3, "records": [{"id": "unshaped"}]}"#).unwrap();
    let inventory = json::parse(r#"{"baseline": 3}"#).unwrap();
    let shown = |(refusals, reported): (Vec<super::Refusal>, _)| {
        let lines = refusals.iter().map(|refusal| {
            let record = json::line(&refusal.record);
            format!("{} {record} {}", refusal.code, refusal.reason)
        });
        (lines.collect(), json::line(&reported))
    };
    judged(starts, root, &catalog, &inventory, &[])
        .map(shown)
        .map_err(|fault| (fault.to_string(), fault.found_no_room()))
}

fn started(scratch: &Path) -> (Vec<String>, PathBuf) {
    let words = fs::read_to_string(scratch.join("supervisor.words")).expect("the words");
    let words: Vec<String> = words.lines().map(str::to_owned).collect();
    let inventory = words[9].strip_prefix("--inventory=").expect("the option");
    let staged = Path::new(inventory)
        .parent()
        .expect("a directory")
        .to_owned();
    (words, staged)
}

fn absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// The supervisor gets the census's limits and the classifier's command with one file for each
/// input, both in one new directory under the root that the census is given, a directory of
/// the case's own and not the process's temporary directory. The staged catalog holds the
/// shape-valid records alone, and the directory is gone once the census returns.
#[test]
fn the_census_starts_the_classifier_under_its_limits_on_two_staged_files_it_removes() {
    let scratch = Scratch::new("census-start");
    let root = scratch.0.join("root");
    fs::create_dir(&root).expect("the root is made");
    assert_ne!(root, std::env::temp_dir());
    let copies =
        "cp \"${9#--catalog=}\" \"$0.catalog\"; cp \"${10#--inventory=}\" \"$0.inventory\"\n";
    let document = "echo '{\"refusals\": [], \"reported\": [\"kernel\"]}'\n";
    let starts = stand_in(&scratch, &format!("{WORDS}{copies}{document}"));
    assert_eq!(
        census(&starts, &root),
        Ok((vec![], "[\"kernel\"]".to_owned()))
    );
    let (words, staged) = started(&scratch.0);
    let word = |option: &str| format!("--{option}={}", staged.join(option).display());
    let (catalog, inventory) = (word("catalog") + ".json", word("inventory") + ".json");
    let expected = [
        "bounded-start",
        "--seconds",
        "60",
        "--bytes",
        "1048576",
        "--",
        "classify-atomics",
        "check",
        catalog.as_str(),
        inventory.as_str(),
    ];
    assert_eq!(words, expected);
    assert_eq!((CENSUS.seconds(), CENSUS.bytes()), (60, 1 << 20));
    assert_eq!(staged.parent(), Some(root.as_path()));
    let name = staged.file_name().expect("a name").to_string_lossy();
    assert!(name.starts_with("classify-atomics-"), "{name}");
    let copy = |name: &str| fs::read_to_string(scratch.0.join(name)).expect("a copy");
    assert_eq!(copy("supervisor.catalog"), "{\"records\": []}");
    assert_eq!(copy("supervisor.inventory"), "{\"baseline\": 3}");
    assert!(absent(&staged), "{} stands", staged.display());
}

/// The census removes the entries that it made and no other. A directory that stands in the staging
/// directory's place at the classifier's end stays, with what it holds under whatever name and also
/// where it is empty, and so does a file in the place of a staged one.
#[test]
fn the_census_removes_no_entry_that_it_did_not_stage() {
    let moved = "mv \"$d\" \"$0.moved\"\nmkdir \"$d\"\n";
    let filled = "echo kept > \"$d/other\"\necho kept > \"$d/catalog.json\"\n";
    let renamed = "mv \"$d/catalog.json\" \"$0.moved\"\necho kept > \"$d/catalog.json\"\n";
    for (replaced, left) in [
        (format!("{moved}{filled}"), &["catalog.json", "other"][..]),
        (moved.to_owned(), &[]),
        (renamed.to_owned(), &["catalog.json"]),
    ] {
        let scratch = Scratch::new("census-replaced");
        let place = "d=$(dirname \"${9#--catalog=}\")\nprintf '%s\\n' \"$d\" > \"$0.place\"\n";
        let starts = stand_in(&scratch, &format!("{place}{replaced}{EMPTY}"));
        assert_eq!(census(&starts, &scratch.0), Ok((vec![], "[]".to_owned())));
        let place = fs::read_to_string(scratch.0.join("supervisor.place")).expect("the place");
        let place = Path::new(place.trim_end());
        let entries = fs::read_dir(place).expect("the directory");
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, left, "{replaced}");
        for name in left {
            let held = fs::read_to_string(place.join(name)).expect("the entry");
            assert_eq!(held, "kept\n", "{replaced}");
        }
    }
}

/// The staging directory is moved away under the classifier, and a link stands at its name, to a directory
/// that holds the staged catalog's own file under the staged name. The census finds its files in the
/// directory that it holds open: both are gone there. It follows no link: the link stays, and so does the
/// other directory's name, whose file is the one that the census made.
#[test]
fn the_census_takes_its_files_away_below_the_directory_it_holds_and_follows_no_link_at_its_name() {
    let scratch = Scratch::new("census-linked");
    let [moved, other] =
        ["moved", "other"].map(|name| scratch.0.join(format!("supervisor.{name}")));
    fs::create_dir(&other).expect("the other directory is made");
    let exchanged = "d=$(dirname \"${9#--catalog=}\")\nprintf '%s\\n' \"$d\" > \"$0.place\"\n\
         ln \"$d/catalog.json\" \"$0.other/catalog.json\"\nmv \"$d\" \"$0.moved\"\nln -s \"$0.other\" \"$d\"\n";
    let starts = stand_in(&scratch, &format!("{exchanged}{EMPTY}"));
    assert_eq!(census(&starts, &scratch.0), Ok((vec![], "[]".to_owned())));
    let place = fs::read_to_string(scratch.0.join("supervisor.place")).expect("the place");
    let link = fs::read_link(place.trim_end()).expect("the link stays");
    assert_eq!(link, other);
    assert_eq!(
        (names_in(&moved), names_in(&other)),
        (vec![], vec!["catalog.json".into()])
    );
}

/// The staging directory is moved away ahead of its first file, and another one stands at its name. Both files are
/// made in the directory that the census holds open, where its removal looks for them, and the other one stays empty.
#[test]
fn the_census_makes_its_files_below_the_directory_it_holds() {
    let scratch = Scratch::new("census-exchanged");
    let [directory, moved] = ["staging", "moved"].map(|name| scratch.0.join(name));
    fs::create_dir(&directory).expect("the staging directory is made");
    let held = File::open(&directory).expect("the staging directory is held");
    fs::rename(&directory, &moved).expect("the staging directory is moved");
    fs::create_dir(&directory).expect("another directory takes the name");
    let starts = stand_in(&scratch, EMPTY);
    let empty = json::parse("{}").unwrap();
    let mut made = Vec::new();
    let ran = staged(&starts, &directory, &held, &empty, &empty, &mut made);
    assert!(ran.is_ok(), "the stand-in starts");
    assert_eq!(
        (names_in(&moved), names_in(&directory)),
        (vec!["catalog.json".into(), "inventory.json".into()], vec![])
    );
}

/// The classifier places a witness by the records it is handed, with the shape check of the
/// admission, so the staged catalog holds a record that the check admits whole, as the checkout's
/// first record stands here, and leaves out one that it refuses.
#[test]
fn the_staged_catalog_holds_an_admitted_record_whole() {
    let scratch = Scratch::new("census-whole");
    let copy = "cp \"${9#--catalog=}\" \"$0.catalog\"\n";
    let starts = stand_in(&scratch, &format!("{copy}{EMPTY}"));
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join("verification/obligations.json");
    let committed = json::parse(&fs::read_to_string(path).unwrap()).unwrap();
    let json::Value::Object(committed) = &committed else {
        panic!("a catalog")
    };
    let Some(json::Value::Array(records)) = committed.get("records") else {
        panic!("records")
    };
    let first = json::line(&records[0]);
    let catalog = format!("{{\"records\": [{{\"id\": \"unshaped\"}}, {first}]}}");
    let catalog = json::parse(&catalog).unwrap();
    let inventory = json::parse("{}").unwrap();
    judged(&starts, &scratch.0, &catalog, &inventory, &[]).expect("a document");
    let staged = fs::read_to_string(scratch.0.join("supervisor.catalog")).expect("a copy");
    assert_eq!(staged, format!("{{\"records\": [{first}]}}"));
}

/// The temporary directory is the relative path `-tmp`, so each staged file's path begins with
/// a hyphen. The census hands the classifier each path inside its option's own word, and the
/// classifier's reader takes both words as the options' values: it goes on to read its census
/// file, where a path in a word of its own reads as an option and ends the command at its usage.
#[test]
fn a_staged_path_that_begins_with_a_hyphen_reaches_the_classifier_as_its_option_s_value() {
    let scratch = Scratch::new("census-hyphen");
    let top = scratch.0.clone();
    let mut role = Role::placed(
        scratch,
        "hyphen",
        &format!("{WORDS}{EMPTY}"),
        Path::new("-tmp"),
    );
    let status = role.ended();
    assert!(status.success(), "{status:?}\n{}", role.shown());
    assert_eq!(role.result()[0], "Ok(([], \"[]\"))");
    let words = role.read("supervisor.words").expect("the words");
    let words: Vec<&str> = words.lines().collect();
    assert_eq!(words.len(), 10, "{words:?}");
    let staged = |word: &str, option: &str, file: &str| {
        let path = word
            .strip_prefix(option)
            .unwrap_or_else(|| panic!("{word}"));
        let name = path.strip_prefix("-tmp/classify-atomics-");
        assert!(name.is_some_and(|name| name.ends_with(file)), "{word}");
    };
    staged(words[8], "--catalog=", "/catalog.json");
    staged(words[9], "--inventory=", "/inventory.json");
    let args: Vec<std::ffi::OsString> = words[7..].iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = crate::classify_atomics::command(&top, &args, &mut out, &mut err);
    let census = top.join("verification/atomics/census.json");
    let out = String::from_utf8(out).expect("a document");
    assert_eq!((code, err.as_slice()), (2, &b""[..]), "{out}");
    assert!(
        out.starts_with(&format!(
            "{{\"command\": \"check\", \"error\": \"{}: ",
            census.display()
        )),
        "{out}"
    );
    assert_eq!(role.temporaries(), Vec::<String>::new());
}

/// `census` reports refusals for exit 1 with a nonempty `refusals` list. A mismatched exit and
/// list or a classifier exit outside 0 and 1 produces a crash that names the exit and the
/// document's `error` or the last line of standard error. When `bounded-start` stops the
/// classifier, `census` reports the classifier command and the supervisor's stop reason.
#[test]
fn the_census_judges_the_exit_with_its_document_and_removes_its_files_at_each_end() {
    let refusal = r#"{"refusals": [{"surface": "s", "code": "c", "reason": "r"}], "reported": []}"#;
    let refused = Ok((vec!["census \"s\" c: r".to_owned()], "[]".to_owned()));
    let crash = |reason: &str| Err(format!("{SHOWN} {reason}"));
    let rows = [
        (format!("echo '{refusal}'; exit 1\n"), refused),
        (format!("echo '{refusal}'\n"), crash("exited 0: ")),
        (format!("{EMPTY}exit 1\n"), crash("exited 1: ")),
        (
            "echo '{\"error\": \"no inventory\"}'; exit 2\n".to_owned(),
            crash("exited 2: no inventory"),
        ),
        (
            "echo late >&2; exit 3\n".to_owned(),
            crash("exited 3: late"),
        ),
        (
            "echo 'bounded-start: the limit of 60 seconds passed' >&2; exit 125\n".to_owned(),
            Err("Crash: <command> was stopped: the limit of 60 seconds passed".to_owned()),
        ),
    ];
    for (body, expected) in rows {
        let scratch = Scratch::new("census-exits");
        let found = census(
            &stand_in(&scratch, &format!("{WORDS}{body}")),
            &std::env::temp_dir(),
        );
        let (words, staged) = started(&scratch.0);
        let command = words[6..].join(" ");
        let expected = expected.map_err(|sentence| sentence.replace("<command>", &command));
        assert_eq!(found, expected, "{body}");
        assert!(absent(&staged), "{body}: {} stands", staged.display());
    }
}

/// A valid document of the classifier whose parse finds no room is a crash of the read, which
/// names the command and the reservation, and no document of another form. The stand-in
/// prints a document whose `reported` holds 16,384 numbers. Under the thread's limit the
/// reader is refused the one reservation that takes the array past 4,096 values, room for one
/// more value, and with the limit lifted the same output is the census. The control is an
/// output that is no JSON ahead of its wide array, which is the crash of a classifier that
/// exited 0 with no document under the limit, on no refused request, and without it. A reader
/// on the parser that takes no refusal ends the test executable at the refused reservation,
/// through the allocation error handler. The crash carries the mark of a refused reservation
/// (`Fault::found_no_room`) and the control's carries none; a reader that builds its crash
/// with no mark fails.
#[test]
fn a_document_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_document() {
    use super::test_support::{ROOM, WIDE, no_room, wide};
    use crate::heap::{limited, refusals};

    let document = |first: &str| format!(r#"{{"refusals": [], "reported": {}}}"#, wide(first, "0"));
    let scratch = Scratch::new("census-no-room");
    let starts = stand_in(&scratch, "cat \"$0.printed\"\n");
    let printed = scratch.0.join("supervisor.printed");
    let root = std::env::temp_dir();
    let reported =
        |(refusals, reported): (Vec<String>, String)| (refusals, reported.matches('0').count());
    let judge = || marked_census(&starts, &root).map(reported);

    fs::write(&printed, document("0")).expect("the document is written");
    let fault = format!(
        "{SHOWN} printed an output whose read found no room: {}",
        no_room(&document("0"))
    );
    assert_eq!(refusals(|| limited(ROOM, judge)), (Err((fault, true)), 1));
    assert_eq!(judge(), Ok((Vec::new(), WIDE)));

    fs::write(&printed, document("nope")).expect("the document is written");
    let blamed = Err((format!("{SHOWN} exited 0: "), false));
    assert_eq!(refusals(|| limited(ROOM, judge)), (blamed.clone(), 0));
    assert_eq!(judge(), blamed);
}

const ROLE: &str = "KESTRIKE_CENSUS_ROLE";
const MODE: &str = "KESTRIKE_CENSUS_MODE";

fn role_args() -> [String; 3] {
    [
        "--exact".to_owned(),
        "verify_receipts::census_tests::role_of_a_census".to_owned(),
        "--test-threads=1".to_owned(),
    ]
}

static COUNTED: AtomicUsize = AtomicUsize::new(0);

extern "C" fn counted(_signal: libc::c_int) {
    COUNTED.fetch_add(1, Ordering::SeqCst);
}

/// `act` gives `signal` the action `handler` with `flags` and a mask that holds SIGUSR1 alone.
fn act(signal: i32, handler: libc::sighandler_t, flags: libc::c_int) {
    // SAFETY: all-zero bytes are a valid `sigaction`, `sigemptyset` initializes its mask before
    // `sigaddset` reads it, and `sigaction` only reads the local action.
    let set = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler;
        action.sa_flags = flags;
        libc::sigemptyset(&raw mut action.sa_mask);
        libc::sigaddset(&raw mut action.sa_mask, libc::SIGUSR1);
        libc::sigaction(signal, &raw const action, std::ptr::null_mut())
    };
    assert_eq!(set, 0, "signal {signal} takes its action");
}

/// `action` reads the handler of `signal`, its flags and whether its mask holds SIGUSR1.
fn action(signal: i32) -> (libc::sighandler_t, libc::c_int, bool) {
    // SAFETY: a null new action makes `sigaction` only write the current action into `current`,
    // which all-zero bytes initialize and `sigismember` then reads.
    unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(signal, std::ptr::null(), &raw mut current),
            0
        );
        let masks = libc::sigismember(&raw const current.sa_mask, libc::SIGUSR1) == 1;
        (current.sa_sigaction, current.sa_flags, masks)
    }
}

/// The role runs when this executable is started with `role_args` and `ROLE`, the scratch
/// directory that holds the stand-in `supervisor`. It sets SIGINT, SIGTERM and SIGHUP to their
/// default actions, unblocks them, applies the settings of its `MODE` and runs the census. It
/// writes the census's result and the actions it then reads to `result`. In the mode `after` it
/// then writes `returned` and sleeps for 30 seconds.
#[test]
fn role_of_a_census() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    let Some(scratch) = std::env::var_os(ROLE).filter(|_| started == role_args()) else {
        return;
    };
    let scratch = PathBuf::from(scratch);
    let mode = std::env::var(MODE).expect("the role is given a mode");
    let handler = counted as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for signal in SIGNALS {
        act(signal, libc::SIG_DFL, 0);
    }
    process::mask(libc::SIG_UNBLOCK, &process::handled_set()).expect("the mask changes");
    match mode.as_str() {
        "sigchld-ignored" => act(libc::SIGCHLD, libc::SIG_IGN, 0),
        "sigchld-nocldwait" => act(libc::SIGCHLD, libc::SIG_DFL, libc::SA_NOCLDWAIT),
        "handler" => {
            act(libc::SIGHUP, handler, libc::SA_NODEFER);
            act(libc::SIGINT, libc::SIG_IGN, 0);
        }
        "blocked" => {
            thread::spawn(|| {
                loop {
                    thread::park();
                }
            });
            // SAFETY: `sigemptyset` initializes the set before `sigaddset` and the mask read it.
            let term = unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&raw mut set);
                libc::sigaddset(&raw mut set, libc::SIGTERM);
                set
            };
            process::mask(libc::SIG_BLOCK, &term).expect("the mask changes");
        }
        _ => {}
    }
    let starts = Starts::of(Path::new("/bin/sh"), &scratch.join("supervisor"));
    let unread = (mode == "unopened").then(|| umask(Mode::RUSR));
    let result = census(&starts, &std::env::temp_dir());
    if let Some(before) = unread {
        umask(before);
    }
    let (hup, int, term) = (
        action(libc::SIGHUP),
        action(libc::SIGINT),
        action(libc::SIGTERM),
    );
    let flags = hup.1 & (libc::SA_NODEFER | libc::SA_RESTART);
    let actions = format!(
        "hup handler {} flags {} mask {} taken {}; int ignored {}; term default {}",
        hup.0 == handler,
        flags == libc::SA_NODEFER,
        hup.2,
        COUNTED.load(Ordering::SeqCst),
        int.0 == libc::SIG_IGN,
        term.0 == libc::SIG_DFL,
    );
    fs::write(scratch.join("result"), format!("{result:?}\n{actions}\n")).unwrap();
    if mode == "after" {
        fs::write(scratch.join("returned"), "returned\n").unwrap();
        thread::sleep(Duration::from_secs(30));
    }
}

/// The longest wait for a file of a role and for a process to leave `/proc`.
const APPEARS: Duration = Duration::from_secs(60);

/// The longest wait for a role's end, past the 20 seconds a start waits for its supervisor
/// behind the close and the 10 seconds behind a SIGKILL.
const ENDS: Duration = Duration::from_secs(90);

/// A started role with its scratch directory, which holds the stand-in `supervisor`, the
/// role's temporary directory and both of its streams in `log`. The drop kills and reaps a role
/// that still runs.
struct Role {
    scratch: Scratch,
    temporaries: PathBuf,
    child: Child,
}

impl Role {
    fn start(mode: &str, supervisor: &str) -> Self {
        let scratch = Scratch::new("census-role");
        let temporary = scratch.0.join("tmp");
        Self::placed(scratch, mode, supervisor, &temporary)
    }

    /// `placed` starts the role as the leader of a new process group, in `scratch` as its
    /// working directory with `temporary` as its `TMPDIR`, a new directory that the role reaches
    /// by that path from `scratch`.
    fn placed(scratch: Scratch, mode: &str, supervisor: &str, temporary: &Path) -> Self {
        fs::write(scratch.0.join("supervisor"), supervisor).expect("the script is written");
        let temporaries = scratch.0.join(temporary);
        fs::create_dir(&temporaries).expect("the directory is made");
        let log = File::create(scratch.0.join("log")).expect("the log opens");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(role_args())
            .current_dir(&scratch.0)
            .process_group(0)
            .env(ROLE, &scratch.0)
            .env(MODE, mode)
            .env("TMPDIR", temporary)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("the log is shared"))
            .stderr(log);
        let child = command.spawn().expect("the role starts");
        Self {
            scratch,
            temporaries,
            child,
        }
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.scratch.0.join(name)).ok()
    }

    fn until(&self, name: &str) -> String {
        let begun = Instant::now();
        loop {
            if let Some(text) = self.read(name).filter(|text| text.ends_with('\n')) {
                return text;
            }
            assert!(begun.elapsed() < APPEARS, "no {name}\n{}", self.shown());
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn signal(&self, signal: i32) {
        let id = libc::pid_t::try_from(self.child.id()).expect("an id fits");
        // SAFETY: `kill` takes two integers. The role is this process's unreaped child, so `id`
        // names it.
        assert_eq!(
            unsafe { libc::kill(id, signal) },
            0,
            "the role takes {signal}"
        );
    }

    /// `signal_group` sends `signal` to every process of the group the role leads.
    fn signal_group(&self, signal: i32) {
        let id = libc::pid_t::try_from(self.child.id()).expect("an id fits");
        // SAFETY: `kill` takes two integers. The role is this process's unreaped child and leads
        // its group, so `-id` names that group.
        assert_eq!(
            unsafe { libc::kill(-id, signal) },
            0,
            "the role's group takes {signal}"
        );
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().expect("the role polls").is_none()
    }

    fn ended(&mut self) -> ExitStatus {
        let status = process::exited_within(&mut self.child, ENDS, None).expect("the role polls");
        status.unwrap_or_else(|| panic!("the role runs on\n{}", self.shown()))
    }

    fn result(&self) -> Vec<String> {
        let result = self.read("result").unwrap_or_default();
        result.lines().map(str::to_owned).collect()
    }

    fn temporaries(&self) -> Vec<String> {
        names_in(&self.temporaries)
    }

    fn shown(&self) -> String {
        self.read("log").unwrap_or_default()
    }
}

impl Drop for Role {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn left(recorded: &str) -> bool {
    let process = Path::new("/proc").join(recorded.trim());
    let begun = Instant::now();
    while process.exists() && begun.elapsed() < APPEARS {
        thread::sleep(Duration::from_millis(10));
    }
    recorded.trim().parse::<u32>().is_ok() && !process.exists()
}

/// A verifier that takes SIGINT, SIGTERM or SIGHUP inside the start closes the supervisor's
/// standard input and waits for the supervisor to exit: the supervisor has written `closed` and
/// reaped its tool when the verifier ends. The verifier terminates with the same signal after
/// removing the staged directory.
#[test]
fn a_signal_inside_the_start_stops_the_tool_and_ends_the_verifier_behind_its_cleanup() {
    for signal in SIGNALS {
        let mut role = Role::start("inside", SUPERVISES);
        role.until("supervisor.ready");
        assert_eq!(role.temporaries().len(), 1, "the staged directory stands");
        role.signal(signal);
        let status = role.ended();
        assert_eq!(
            status.signal(),
            Some(signal),
            "{status:?}\n{}",
            role.shown()
        );
        assert_eq!(role.read("supervisor.closed").as_deref(), Some("closed\n"));
        assert!(left(&role.until("supervisor.tool")), "the tool runs on");
        assert_eq!(role.temporaries(), Vec::<String>::new());
    }
}

/// A umask that takes the owner's read bit lets the census make its staging directory and refuses
/// the open of it. The census ends with the fault of that open and leaves no directory. A process
/// that passes permission checks opens the directory and gives the census's answer.
#[test]
fn a_staging_directory_that_does_not_open_is_removed() {
    let mut role = Role::start("unopened", EMPTY);
    let status = role.ended();
    assert!(status.success(), "{status:?}\n{}", role.shown());
    let result = role.result();
    assert_eq!(
        result[0].starts_with("Err("),
        !geteuid().is_root(),
        "{result:?}"
    );
    assert_eq!(role.temporaries(), Vec::<String>::new());
}

/// The verifier alone holds the write end of the supervisor's standard input, so a SIGKILL of
/// the verifier closes it: the supervisor then stops its tool.
#[test]
fn a_killed_verifier_leaves_no_tool_behind_its_supervisor() {
    let mut role = Role::start("inside", SUPERVISES);
    role.until("supervisor.ready");
    role.signal(libc::SIGKILL);
    assert_eq!(role.ended().signal(), Some(libc::SIGKILL));
    assert_eq!(role.until("supervisor.closed"), "closed\n");
    assert!(left(&role.until("supervisor.tool")), "the tool runs on");
}

/// The tool leads a session of its own and the verifier's whole process group takes SIGKILL.
/// The supervisor leads a group of its own, so it outlives that kill, reads the end of its
/// standard input and stops its tool.
#[test]
fn a_kill_of_the_verifier_s_group_leaves_the_supervisor_to_stop_its_tool() {
    let supervises = SUPERVISES.replace("sleep 600", "setsid sleep 600");
    let mut role = Role::start("inside", &supervises);
    role.until("supervisor.ready");
    role.signal_group(libc::SIGKILL);
    assert_eq!(role.ended().signal(), Some(libc::SIGKILL));
    assert_eq!(role.until("supervisor.closed"), "closed\n");
    assert!(left(&role.until("supervisor.tool")), "the tool runs on");
}

/// The supervisor exits while a process it started holds both of its streams open. The
/// verifier reaps the supervisor and keeps reading. On SIGTERM, the verifier removes the staged
/// directory and terminates with SIGTERM while the descendant holds both streams open.
#[test]
fn a_signal_while_a_descendant_holds_the_streams_ends_the_verifier_behind_its_cleanup() {
    let holds = "sleep 30 &\necho $! > \"$0.holder\"\necho $$ > \"$0.ready\"\n";
    let mut role = Role::start("inside", holds);
    assert!(left(&role.until("supervisor.ready")), "the supervisor ends");
    thread::sleep(Duration::from_millis(300));
    assert!(role.running(), "the verifier reads on\n{}", role.shown());
    role.signal(libc::SIGTERM);
    let status = role.ended();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{}", role.shown());
    assert_eq!(role.temporaries(), Vec::<String>::new());
    let holder = role.until("supervisor.holder");
    assert!(Path::new("/proc").join(holder.trim()).exists());
}

/// The census has returned and its guard has ended: each of the three signals has its default
/// action again and ends the verifier.
#[test]
fn a_signal_behind_the_census_ends_the_verifier_by_its_default_action() {
    for signal in SIGNALS {
        let mut role = Role::start("after", EMPTY);
        role.until("returned");
        assert_eq!(role.result()[0], "Ok(([], \"[]\"))");
        role.signal(signal);
        let status = role.ended();
        assert_eq!(
            status.signal(),
            Some(signal),
            "{status:?}\n{}",
            role.shown()
        );
    }
}

/// SIGHUP has a handler with `SA_NODEFER` and a mask of SIGUSR1, and SIGINT is ignored. A
/// SIGHUP inside the start ends the start as a crash, and the guard's end gives SIGHUP that
/// handler, flags and mask again and raises the signal for it once. SIGINT stays ignored and
/// SIGTERM has its default action.
#[test]
fn the_census_restores_a_handler_with_its_flags_and_mask_and_hands_it_the_signal_once() {
    let mut role = Role::start("handler", SUPERVISES);
    role.until("supervisor.ready");
    role.signal(libc::SIGHUP);
    let status = role.ended();
    assert!(status.success(), "{status:?}\n{}", role.shown());
    let result = role.result();
    let crash = &result[0];
    assert!(
        crash.starts_with("Err(\"Crash: classify-atomics check --catalog=")
            && crash.ends_with(&format!(" was interrupted by signal 1{AT_CLOSE}\")")),
        "{crash}"
    );
    assert_eq!(
        result[1],
        "hup handler true flags true mask true taken 1; int ignored true; term default true"
    );
    assert_eq!(role.read("supervisor.closed").as_deref(), Some("closed\n"));
    assert!(left(&role.until("supervisor.tool")), "the tool runs on");
    assert_eq!(role.temporaries(), Vec::<String>::new());
}

/// The thread that runs the census blocks SIGTERM and another thread takes it. The guard's end
/// unblocks the signal in the census's thread and raises it, so the verifier ends by SIGTERM.
#[test]
fn a_signal_taken_on_another_thread_ends_a_verifier_whose_thread_blocks_it() {
    let mut role = Role::start("blocked", SUPERVISES);
    role.until("supervisor.ready");
    role.signal(libc::SIGTERM);
    let status = role.ended();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{}", role.shown());
    assert_eq!(role.read("supervisor.closed").as_deref(), Some("closed\n"));
    assert_eq!(role.temporaries(), Vec::<String>::new());
}

/// Under a SIGCHLD action that makes the kernel reap each child, the census is a crash that
/// names the action. The verifier rejects the census before supervisor startup and removes the
/// staged directory.
#[test]
fn a_census_under_an_auto_reaping_sigchld_is_refused_before_any_start() {
    let rows = [
        ("sigchld-ignored", process::SIGCHLD_IGNORED),
        ("sigchld-nocldwait", process::SIGCHLD_NOCLDWAIT),
    ];
    for (mode, reason) in rows {
        let mut role = Role::start(mode, &format!("touch \"$0.ran\"\n{EMPTY}"));
        let status = role.ended();
        assert!(status.success(), "{mode}: {status:?}\n{}", role.shown());
        let crash = &role.result()[0];
        assert!(
            crash.starts_with("Err(\"Crash: classify-atomics check --catalog=")
                && crash.ends_with(&format!(" {reason}\")")),
            "{mode}: {crash}"
        );
        assert_eq!(role.read("supervisor.ran"), None, "{mode}");
        assert_eq!(role.temporaries(), Vec::<String>::new(), "{mode}");
    }
}
