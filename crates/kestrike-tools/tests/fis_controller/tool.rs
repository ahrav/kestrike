use std::ffi::OsString;

use std::time::{Duration, Instant};

use kestrike_tools::json::Value;
use kestrike_tools::tools::fis_controller::{reported, run};

use crate::fis_support::entered::{enter, table_args};
use crate::fis_support::process::{Fixture, LIMIT, Run, volume};
use crate::fis_support::role_aws::object;
use crate::fis_support::window::{ignores, passed, role, window, window_with_paths};
use crate::fis_support::{Change, Input, Inputs, listing, tree};
use crate::host_stop_controller::script::Token;

const UNDECLARED: Change = (Input::Names, &[], Some(r#"["undeclared"]"#));

const REFUSAL: &str =
    "is not an episode name of letters, digits, '.', '_' and '-' starting with a letter or digit";

/// The valid episode `e1` is the control arm for the undeclared profile all three runs share.
#[test]
fn an_episode_with_a_separator_or_a_parent_component_ends_at_the_reader_and_writes_nothing() {
    for (spelled, episode) in [
        (r#""../x""#, "../x"),
        (r#""a/b""#, "a/b"),
        (r#""e1""#, "e1"),
    ] {
        let fixture = Fixture::new("tool-episode");
        let inputs = Inputs::changed(&[(Input::Episode, &[], Some(spelled)), UNDECLARED]);
        let args = table_args(&fixture, &inputs);
        let before = listing(fixture.scratch.path());
        let entered = enter(&args, &fixture.environ(&[]));
        assert_eq!(entered.code, Some(2), "{episode}: {entered:?}");
        if episode == "e1" {
            assert!(
                entered.out.starts_with("rejected input: Rejected: "),
                "{entered:?}"
            );
            assert_ne!(
                listing(fixture.scratch.path()),
                before,
                "the run past the reader writes the custody directory"
            );
            continue;
        }
        assert_eq!(entered.out, "", "{episode}");
        let line = format!("argument --episode: '{episode}' {REFUSAL}");
        assert_eq!(entered.error_line(), Some(line.as_str()), "{episode}");
        assert_eq!(listing(fixture.scratch.path()), before, "{episode}");
    }
}

fn caught(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .expect("the status names the caught signals");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    mask & (1 << (signal - 1)) != 0
}

#[test]
fn the_tool_s_root_leaves_sigterm_and_sigint_caught_and_sigxfsz_ignored() {
    let name = "fis_controller::tool::the_tool_s_root_leaves_sigterm_and_sigint_caught_and_sigxfsz_ignored";
    let Some(role) = role() else {
        for (role, option) in [
            ("default", "--default-signal=TERM,INT,XFSZ"),
            ("ignored", "--ignore-signal=TERM,INT,XFSZ"),
        ] {
            passed(role, &window(name, role, &[option], &[]));
        }
        return;
    };
    let ignored = role == "ignored";
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGXFSZ] {
        assert_eq!(ignores(signal), ignored, "{role}: {signal}");
        assert!(!caught(signal), "{role}: {signal}");
    }
    let code = run(&tree(), &[OsString::from("--help")]);
    drop(std::panic::take_hook());
    assert_eq!(code, 0, "{role}");
    for signal in [libc::SIGTERM, libc::SIGINT] {
        assert!(caught(signal), "{role}: {signal}");
        assert!(!ignores(signal), "{role}: {signal}");
    }
    assert!(ignores(libc::SIGXFSZ), "{role}");
}

fn ordered(source: &str) -> Result<(), String> {
    let tokens = crate::host_stop_controller::script::tokens(source);
    let ident = |token: &Token, name: &str| matches!(token, Token::Ident(found) if found == name);
    let body = tokens
        .windows(2)
        .position(|pair| ident(&pair[0], "fn") && ident(&pair[1], "run"))
        .ok_or("the root defines no run")?;
    let call = |name: &str| {
        tokens[body..]
            .windows(2)
            .position(|pair| ident(&pair[0], name) && pair[1] == Token::Punct('('))
            .map(|offset| body + offset)
            .ok_or_else(|| format!("run calls no {name}"))
    };
    let (install, ignore, entry) = (
        call("install_each")?,
        call("ignore_file_size_signal")?,
        call("entry_with_lane")?,
    );
    if entry < install || entry < ignore {
        return Err("run calls entry ahead of the handlers or SIGXFSZ".to_owned());
    }
    if tokens[body..install]
        .iter()
        .any(|token| ident(token, "thread") || ident(token, "spawn"))
    {
        return Err("run starts a thread ahead of the handlers".to_owned());
    }
    let mut first = body
        + tokens[body..]
            .iter()
            .position(|token| *token == Token::Punct('{'))
            .ok_or("run has no body")?
        + 1;
    while ident(&tokens[first], "use") {
        first += tokens[first..]
            .iter()
            .position(|token| *token == Token::Punct(';'))
            .ok_or("a use item ends")?
            + 1;
    }
    let opening = [
        Token::Ident("if".to_owned()),
        Token::Ident("let".to_owned()),
        Token::Ident("Err".to_owned()),
        Token::Punct('('),
        Token::Ident("error".to_owned()),
        Token::Punct(')'),
        Token::Punct('='),
        Token::Ident("install_each".to_owned()),
    ];
    if !tokens[first..].starts_with(&opening) {
        return Err("run's first statement is no install_each".to_owned());
    }
    Ok(())
}

#[test]
fn the_tool_s_root_installs_the_handlers_and_ignores_sigxfsz_ahead_of_any_thread_and_the_entry() {
    let path = tree().join("crates/kestrike-tools/src/tools/fis_controller.rs");
    let source = std::fs::read_to_string(&path).expect("the root reads");
    assert_eq!(ordered(&source), Ok(()));
    let first = "    use crate::process::ignore_file_size_signal;\n";
    let entry =
        "        || entry_with_lane(top, args, &environ, &mut out, &mut err, &DELIVERED, lane),\n";
    for anchor in [first, entry] {
        assert_eq!(source.matches(anchor).count(), 1, "{anchor}");
    }
    let early = source
        .replacen(entry, "", 1)
        .replacen(first, &format!("{first}{entry}"), 1);
    assert_eq!(
        ordered(&early),
        Err("run calls entry ahead of the handlers or SIGXFSZ".to_owned())
    );
    let threaded = source.replacen(
        first,
        &format!("{first}    std::thread::spawn(|| {{}});\n"),
        1,
    );
    assert_eq!(
        ordered(&threaded),
        Err("run starts a thread ahead of the handlers".to_owned())
    );
    let read_first = source.replacen(
        first,
        &format!("{first}    let _env: Vec<_> = std::env::vars_os().collect();\n"),
        1,
    );
    assert_eq!(
        ordered(&read_first),
        Err("run's first statement is no install_each".to_owned())
    );
}

#[test]
fn a_panic_that_escapes_the_entry_is_one_line_and_exit_101() {
    for (ran, line) in [
        (
            Box::new(|| -> u8 { panic!("two\nlines") }) as Box<dyn FnOnce() -> u8>,
            "fis-controller: two lines\n",
        ),
        (
            Box::new(|| -> u8 { std::panic::panic_any(7u8) }),
            "fis-controller: a panic that holds no text\n",
        ),
    ] {
        let mut err = Vec::new();
        assert_eq!(reported(ran, &mut err), 101, "{line}");
        assert_eq!(String::from_utf8(err).expect("UTF-8"), line);
    }
    let mut err = Vec::new();
    assert_eq!(
        reported(|| 3, &mut err),
        3,
        "the entry's code passes through"
    );
    assert!(err.is_empty(), "an entry that returns writes nothing more");
}

fn built(fixture: &mut Fixture) {
    fixture.program = Some(vec![
        OsString::from(env!("CARGO_BIN_EXE_kestrike-tools")),
        tree().into_os_string(),
        OsString::from("fis-controller"),
    ]);
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_built_tool_holds_an_episode_rejects_input_and_records_a_sigterm() {
    let mut fixture = Fixture::new("tool-built");
    built(&mut fixture);
    let ran = fixture.run_episode(Run::default());
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    assert_eq!(ran.text("verdict"), "HELD", "{}", ran.out());
    assert!(
        ran.stdout.contains("fis-read-latency: HELD"),
        "{}",
        ran.out()
    );

    let undeclared = || Run {
        profile: Some("undeclared"),
        ..Run::default()
    };
    let by_tool = fixture.run_episode(undeclared());
    fixture.program = None;
    let by_role = fixture.run_episode(undeclared());
    assert_eq!(by_tool.code, Some(2), "{}", by_tool.out());
    assert!(
        by_tool.stdout.starts_with("rejected input: "),
        "{}",
        by_tool.out()
    );
    assert_eq!(
        (by_tool.code, &by_tool.stdout, &by_tool.stderr),
        (by_role.code, &by_role.stdout, &by_role.stderr)
    );

    let mut fixture = Fixture::new("tool-built-signal");
    fixture.plan(
        Some(object(vec![
            ("volumes", Value::Array(vec![volume(&[])])),
            (
                "hang",
                object(vec![("describe-volumes", Value::Float(5.0))]),
            ),
        ])),
        None,
    );
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(1u64.into()))]);
    fixture.write_operator();
    let argv = fixture.argv(&Run::default(), &manifest);
    let environ = fixture.environ(&[]);
    built(&mut fixture);
    let running = fixture.start(&argv, &environ);
    let begun = Instant::now();
    while !fixture
        .calls()
        .iter()
        .any(|call| call == "ec2 describe-volumes")
    {
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the describe began"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = libc::pid_t::try_from(running.pid()).expect("a process id fits");
    // SAFETY: `running` holds the tool unreaped, so `pid` names that child alone.
    assert_eq!(
        unsafe { libc::kill(pid, libc::SIGTERM) },
        0,
        "the signal is sent"
    );
    let ran = fixture.finish(running.wait(LIMIT));
    assert_eq!(ran.code, Some(5), "{}", ran.out());
    assert_eq!(ran.text("status"), "CONTROLLER_LOST", "{}", ran.out());
}

/// Makes `number` name the open file of `source`.
fn set(source: std::os::fd::BorrowedFd<'_>, number: i32) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: `dup2` takes two descriptors by value, and `source` is open for the call. Its
    // callers pass 1 or 2 of a window as `number`: no value of the process owns those numbers,
    // the standard library's handles borrow them, and a window runs one case on one test thread,
    // so no other code relies on what they name between a placement and its return.
    let placed = unsafe { libc::dup2(source.as_raw_fd(), number) };
    if placed == number {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// A file at descriptor 1 or 2 of a window, with the copy of the descriptor that stood there.
/// [`Placed::back`] puts the copy back and returns the result. A drop without it, as on an
/// unwind, puts the copy back too and passes over a failure.
struct Placed {
    saved: std::os::fd::OwnedFd,
    number: i32,
    back: bool,
}

impl Placed {
    /// Puts `source` at `number`, which is 1 or 2, in a process that is a window. The copy is a
    /// descriptor above 2 that closes on exec.
    ///
    /// # Panics
    ///
    /// For another number or outside a window, before any descriptor changes, and where the copy
    /// or the placement fails.
    fn at(source: &impl std::os::fd::AsFd, number: i32) -> Self {
        use std::os::fd::{FromRawFd, OwnedFd};
        assert!(
            matches!(number, 1 | 2),
            "{number} is neither standard output nor standard error"
        );
        assert!(
            role().is_some(),
            "a standard descriptor is replaced in a window alone"
        );
        // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor by value and touches no
        // memory of the caller.
        let saved = unsafe { libc::fcntl(number, libc::F_DUPFD_CLOEXEC, 3) };
        assert!(saved >= 0, "fcntl: {}", std::io::Error::last_os_error());
        // SAFETY: `saved` is a descriptor the `fcntl` above just made, which nothing else owns.
        let saved = unsafe { OwnedFd::from_raw_fd(saved) };
        let placed = Self {
            saved,
            number,
            back: false,
        };
        set(source.as_fd(), number).unwrap_or_else(|error| panic!("dup2: {error}"));
        placed
    }

    fn back(mut self) -> std::io::Result<()> {
        use std::os::fd::AsFd;
        let put = set(self.saved.as_fd(), self.number);
        self.back = put.is_ok();
        put
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        use std::os::fd::AsFd;
        if !self.back {
            let _ = set(self.saved.as_fd(), self.number);
        }
    }
}

/// In a window, a file stands at descriptor 1, and in the second arm at descriptor 2 as well,
/// when the case unwinds. The lines the window writes behind each unwind reach its own standard
/// output and standard error, and the file holds the lines written while it stood there, which
/// shows that the placement held until the unwind. A placement at descriptor 3 is refused, and
/// the line behind it reaches the window's standard output.
#[test]
fn a_file_placed_at_a_standard_descriptor_is_put_back_when_the_case_unwinds() {
    let name = "fis_controller::tool::a_file_placed_at_a_standard_descriptor_is_put_back_when_the_case_unwinds";
    if role().is_none() {
        let output = window(name, "unwound", &[], &[]);
        passed("unwound", &output);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for arm in ["one", "two"] {
            let line = format!("behind {arm}: standard output\n");
            assert!(stdout.contains(&line), "{arm}: {stdout}{stderr}");
            let line = format!("behind {arm}: standard error\n");
            assert!(stderr.contains(&line), "{arm}: {stdout}{stderr}");
        }
        assert!(!stdout.contains("held "), "{stdout}");
        assert!(!stderr.contains("held "), "{stderr}");
        assert!(
            stdout.contains("behind the refusal: standard output\n"),
            "{stdout}{stderr}"
        );
        return;
    }
    let scratch = crate::fis_support::Folder::new("tool-placed");
    let sink = scratch.file("sink", b"");
    for (arm, both) in [("one", false), ("two", true)] {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(&sink)
            .expect("the file opens for writing");
        let unwound = std::panic::catch_unwind(|| -> () {
            let _out = Placed::at(&file, 1);
            println!("held {arm}: standard output");
            let _err = both.then(|| Placed::at(&file, 2));
            if both {
                eprintln!("held {arm}: standard error");
            }
            std::panic::resume_unwind(Box::new("the case unwinds"));
        });
        assert!(unwound.is_err(), "{arm}");
        println!("behind {arm}: standard output");
        eprintln!("behind {arm}: standard error");
    }
    assert_eq!(
        std::fs::read_to_string(&sink).expect("the file reads"),
        "held one: standard output\nheld two: standard output\nheld two: standard error\n"
    );
    let file = std::fs::File::open(&sink).expect("the file opens");
    let refused = std::panic::catch_unwind(|| Placed::at(&file, 3));
    assert!(refused.is_err(), "descriptor 3 is no standard descriptor");
    println!("behind the refusal: standard output");
}

/// Each window is a child of the case that makes a fixture of its own and runs the tool's root
/// on a campaign of two profiles. The window's environment names no mappings file, so each
/// episode ends `INVALID` with a receipt and makes no call. The window `read-only` runs the
/// root with descriptor 2 opened for reading alone, so each write of standard error fails with
/// `EBADF`; the window `writable` is the control, which runs both profiles.
#[test]
fn the_tool_s_root_exits_120_where_descriptor_2_takes_no_write() {
    let name = "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_2_takes_no_write";
    let first = "fis-read-latency: INVALID: KESTRIKE_MAPPINGS names no mappings file\n";
    let second = "fis-write-latency: INVALID: KESTRIKE_MAPPINGS names no mappings file\n";
    let rejected = "rejected input: OSError: [Errno 9] Bad file descriptor\n";
    let Some(role) = role() else {
        let platform = crate::fis_support::process::PLATFORM;
        for (role, code) in [("writable", 2), ("read-only", 120)] {
            let env = [("KESTRIKE_HARDWARE_PLATFORM", platform)];
            let output = window(name, role, &[], &env);
            passed(role, &output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stdout.contains(&format!("the root returned {code}\n")),
                "{role}: {stdout}{stderr}"
            );
            assert!(stdout.contains(first), "{role}: {stdout}");
            assert_eq!(stdout.contains(second), code == 2, "{role}: {stdout}");
            assert_eq!(stdout.contains(rejected), code == 120, "{role}: {stdout}");
            let lines = stderr.matches("receipt: ").count();
            assert_eq!(lines, if code == 2 { 2 } else { 0 }, "{role}: {stderr}");
        }
        return;
    };
    let fixture = Fixture::new(&format!("tool-err-{role}"));
    let mut inputs = Inputs::base();
    inputs.names = ["fis-read-latency", "fis-write-latency"]
        .map(kestrike_tools::json::Text::from)
        .to_vec();
    let words = table_args(&fixture, &inputs);
    let null = std::fs::File::open("/dev/null").expect("the null device opens for reading");
    let placed = (role == "read-only").then(|| Placed::at(&null, 2));
    let code = run(&tree(), &words);
    drop(std::panic::take_hook());
    if let Some(placed) = placed {
        placed.back().expect("descriptor 2 is put back");
    }
    println!("the root returned {code}");
    let receipt = |profile: &str| {
        let name = format!("artifacts/fis-{profile}-e1-{profile}.json");
        fixture.at(&name).is_file()
    };
    assert!(receipt("fis-read-latency"), "the first receipt is written");
    assert_eq!(
        receipt("fis-write-latency"),
        role == "writable",
        "the second profile runs under a working standard error alone"
    );
}

/// What stands at descriptor 1 for one run of the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sink {
    /// The file `standard-output`, opened for writing: the control.
    Writable,
    /// A datagram socket, which keeps each write as one record. With `tight` its send buffer is
    /// the least the kernel gives, so a campaign's records wait on the reader.
    Records { tight: bool },
    /// The file `standard-output`, opened for reading.
    ReadOnly,
    /// The full device.
    Full,
    /// The writing end of a pipe whose reading end is closed.
    Gone,
    /// A memory file of this many bytes that is sealed against growth: it takes the writes that
    /// end inside it and fails each write that would pass its end.
    Sealed(usize),
}

impl Sink {
    /// The error of a write the sink does not take.
    fn error(self) -> &'static str {
        match self {
            Self::Writable | Self::Records { .. } => "no write fails",
            Self::ReadOnly => "Bad file descriptor (os error 9)",
            Self::Full => "No space left on device (os error 28)",
            Self::Gone => "Broken pipe (os error 32)",
            Self::Sealed(_) => "Operation not permitted (os error 1)",
        }
    }
}

/// What one run of the root left: its code, what the sink's file holds, the bytes that reached
/// descriptor 2, the records a socket at descriptor 1 took, each receipt, each file of the
/// custody directory, and the stand-in's log of calls. A receipt is held without the one member
/// [`timeless`] passes over.
#[derive(PartialEq, Eq)]
struct Rooted {
    code: u8,
    out: Vec<u8>,
    err: Vec<u8>,
    records: Vec<Vec<u8>>,
    receipts: Vec<(OsString, Vec<u8>)>,
    custody: Vec<(OsString, Vec<u8>)>,
    calls: Vec<u8>,
}

impl std::fmt::Debug for Rooted {
    fn fmt(&self, shown: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let named = |files: &[(OsString, Vec<u8>)]| -> Vec<(String, String)> {
            let pair = |(name, bytes): &(OsString, Vec<u8>)| {
                (name.to_string_lossy().into_owned(), text(bytes))
            };
            files.iter().map(pair).collect()
        };
        let records: Vec<String> = self.records.iter().map(|record| text(record)).collect();
        shown
            .debug_struct("Rooted")
            .field("code", &self.code)
            .field("out", &text(&self.out))
            .field("err", &text(&self.err))
            .field("records", &records)
            .field("receipts", &named(&self.receipts))
            .field("custody", &named(&self.custody))
            .field("calls", &text(&self.calls))
            .finish()
    }
}

/// The bytes of the regular file at `path`, read through one descriptor that is opened without
/// following a link and without blocking, and refused past 1 MiB.
fn bytes(path: &std::path::Path) -> Vec<u8> {
    let what = kestrike_tools::json::Text::from("a file the run left");
    kestrike_tools::host_stop::read_bytes(path, &what, 1 << 20)
        .unwrap_or_else(|refusal| panic!("{}: {}", path.display(), refusal.message()))
}

/// The regular files of `directory` by name, each with its bytes, and none where no entry stands
/// at `directory`.
fn files(directory: &std::path::Path) -> Vec<(OsString, Vec<u8>)> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut files: Vec<(OsString, Vec<u8>)> = entries
        .map(|entry| {
            let entry = entry.expect("the entry reads");
            (entry.file_name(), bytes(&entry.path()))
        })
        .collect();
    files.sort();
    files
}

/// `receipt` with `"<host>"` as the value of its member `kernel_nvme_io_timeout`, which each
/// episode reads from the host's kernel. Every other byte stays.
///
/// # Errors
///
/// `receipt` does not hold the member once with a string or `null`.
fn timeless(receipt: &[u8]) -> Result<Vec<u8>, String> {
    let member = regex::bytes::Regex::new(r#""kernel_nvme_io_timeout": ("[^"\n]*"|null)"#)
        .expect("the pattern compiles");
    let found = member.find_iter(receipt).count();
    if found != 1 {
        return Err(format!(
            "the receipt names the kernel's timeout {found} times as a string or null: {}",
            String::from_utf8_lossy(receipt)
        ));
    }
    let host = regex::bytes::NoExpand(br#""kernel_nvme_io_timeout": "<host>""#);
    Ok(member.replace(receipt, host).into_owned())
}

#[test]
fn a_receipt_compares_by_every_byte_but_the_kernel_s_timeout() {
    let receipt = |timeout: &str, verdict: &str| {
        format!("{{\n  \"kernel_nvme_io_timeout\": {timeout},\n  \"verdict\": \"{verdict}\"\n}}\n")
            .into_bytes()
    };
    let read = timeless(&receipt("\"4294967295\"", "HELD"));
    assert_eq!(read, Ok(receipt("\"<host>\"", "HELD")));
    assert_eq!(timeless(&receipt("\"30\"", "HELD")), read);
    assert_eq!(timeless(&receipt("null", "HELD")), read);
    assert_ne!(timeless(&receipt("\"30\"", "INVALID")), read);
    for unread in [
        receipt("30", "HELD"),
        b"{}\n".to_vec(),
        [receipt("null", "HELD"), receipt("null", "HELD")].concat(),
    ] {
        let refused = timeless(&unread);
        assert!(refused.is_err(), "{refused:?}");
    }
}

/// A memory file of `length` bytes that no write can grow, with its offset at its start. The
/// soft file-size limit is read ahead of the file's sizing, so a low limit fails the calling
/// case alone with the limit's reason: a file extended past the limit raises SIGXFSZ, whose
/// default action ends the whole test process.
fn sealed(length: usize) -> std::os::fd::OwnedFd {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: the name is a NUL-terminated literal that outlives the call, and `memfd_create`
    // returns a new descriptor or -1.
    let made = unsafe {
        libc::memfd_create(
            c"standard-output".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    assert!(
        made >= 0,
        "memfd_create: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `made` is a descriptor the call above just made, which nothing else owns.
    let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(made) });
    crate::pre_push_checks::file_size::soft_file_size_at_least(length as u64);
    file.set_len(length as u64)
        .expect("the memory file takes its length");
    // SAFETY: `fcntl` with `F_ADD_SEALS` takes a descriptor and a set of seals by value.
    let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_GROW) };
    assert_eq!(seals, 0, "F_ADD_SEALS: {}", std::io::Error::last_os_error());
    OwnedFd::from(file)
}

/// Sets the send buffer of `socket` to the least the kernel gives a socket.
fn tightened(socket: &std::os::unix::net::UnixDatagram) {
    use std::os::fd::AsRawFd;
    let (mut size, mut length): (libc::c_int, libc::socklen_t) = (1, 4);
    // SAFETY: `size` is a `c_int` of four bytes that outlives both calls, `length` holds its
    // size, and the kernel writes at most `length` bytes to `size` and the count to `length`.
    let read = unsafe {
        let value = (&raw mut size).cast::<libc::c_void>();
        let set = libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            value,
            length,
        );
        assert_eq!(set, 0, "setsockopt: {}", std::io::Error::last_os_error());
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            value,
            &raw mut length,
        )
    };
    assert_eq!(read, 0, "getsockopt: {}", std::io::Error::last_os_error());
    assert!(
        size <= 8192,
        "the send buffer of {size} bytes holds a campaign's records without a reader"
    );
}

/// The record that ends a collection. No line of the controller holds a NUL byte.
const END: &[u8] = b"\0the records end";

/// Starts a thread that takes each record of `taker` until [`END`] and returns them in order.
/// A record that fills the thread's buffer of 64 KiB, or none within two minutes, ends the
/// thread with a panic.
fn collected(taker: std::os::unix::net::UnixDatagram) -> std::thread::JoinHandle<Vec<Vec<u8>>> {
    taker
        .set_read_timeout(Some(Duration::from_secs(120)))
        .expect("the socket takes its limit");
    std::thread::spawn(move || {
        let (mut records, mut record) = (Vec::new(), vec![0; 1 << 16]);
        loop {
            let length = taker.recv(&mut record).expect("a record arrives");
            assert!(length < record.len(), "a record fills the buffer");
            if &record[..length] == END {
                return records;
            }
            records.push(record[..length].to_vec());
        }
    })
}

/// Runs the tool's root on `words` with `sink` at descriptor 1 and the file `standard-error` of
/// `fixture` at descriptor 2, then puts both descriptors back. `out` is what the file
/// `standard-output` holds, or the memory file for [`Sink::Sealed`].
fn rooted(fixture: &Fixture, sink: Sink, words: &[OsString]) -> Rooted {
    use std::io::{Read, Seek};
    use std::os::fd::OwnedFd;
    let file = fixture.scratch.file("standard-output", b"");
    let errors = fixture.scratch.file("standard-error", b"");
    let append = |path: &std::path::Path| {
        let opened = std::fs::OpenOptions::new().append(true).open(path);
        OwnedFd::from(opened.expect("the file opens for writing"))
    };
    let mut socket = None;
    let target = match sink {
        Sink::Writable => append(&file),
        Sink::ReadOnly => OwnedFd::from(std::fs::File::open(&file).expect("the file opens")),
        Sink::Full => OwnedFd::from(super::entry::full_device()),
        Sink::Gone => {
            let (reader, writer) = std::io::pipe().expect("the pipe is made");
            drop(reader);
            OwnedFd::from(writer)
        }
        Sink::Sealed(length) => sealed(length),
        Sink::Records { tight } => {
            let (giver, taker) =
                std::os::unix::net::UnixDatagram::pair().expect("the socket pair is made");
            if tight {
                tightened(&giver);
            }
            let end = giver.try_clone().expect("the socket is copied");
            socket = Some((end, collected(taker)));
            OwnedFd::from(giver)
        }
    };
    let (errors_to, top) = (append(&errors), tree());
    let out = Placed::at(&target, 1);
    let err = Placed::at(&errors_to, 2);
    let code = run(&top, words);
    drop(std::panic::take_hook());
    let back = (out.back(), err.back());
    back.0.expect("descriptor 1 is put back");
    back.1.expect("descriptor 2 is put back");
    let records = socket.map_or_else(Vec::new, |(end, collector)| {
        end.send(END).expect("the end of the records is sent");
        collector.join().expect("the collector takes every record")
    });
    let out = if let Sink::Sealed(_) = sink {
        let (mut memory, mut held) = (std::fs::File::from(target), Vec::new());
        memory.rewind().expect("the memory file rewinds");
        memory
            .read_to_end(&mut held)
            .expect("the memory file reads");
        held
    } else {
        drop(target);
        bytes(&file)
    };
    let calls = fixture.at("calls.log");
    let receipts = files(&fixture.at("artifacts"))
        .into_iter()
        .map(|(name, receipt)| {
            let read = timeless(&receipt).unwrap_or_else(|fault| panic!("{name:?}: {fault}"));
            (name, read)
        })
        .collect();
    Rooted {
        code,
        out,
        err: bytes(&errors),
        records,
        receipts,
        custody: files(&fixture.at("custody")),
        calls: if crate::fis_support::absent(&calls) {
            Vec::new()
        } else {
            bytes(&calls)
        },
    }
}

/// The stand-in for `aws`: it appends the service and the verb of each call to `calls.log` in
/// its own directory and exits 1, which the controller reads as no reply.
const CALLS: &str = "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"$2\" >> \"${0%/*}/calls.log\"\nexit 1\n";

/// The profiles of the checked-in profiles file, in its order.
const PROFILES: [&str; 7] = [
    "fis-read-latency",
    "fis-write-latency",
    "fis-pause",
    "fis-family-stop",
    "fis-read-latency-multi-attach",
    "fis-write-latency-multi-attach",
    "fis-family-stop-multi-attach",
];

/// One text the root writes to standard output in one write, and whether it is a verdict's
/// line, which stands behind its episode's receipt and ahead of the receipt's line.
type Line = (bool, Vec<u8>);

/// One run of the root.
struct Row {
    name: &'static str,
    /// The root's code where descriptor 1 takes every write.
    code: u8,
    /// The profiles of the run's episodes, in the order they run. Each leaves a receipt.
    episodes: &'static [&'static str],
    /// Whether each episode makes one call of the stand-in.
    calls: bool,
    /// The custody directory's files behind the run, each with its bytes.
    custody: &'static [(&'static str, &'static str)],
    /// The run's words, behind what the row plants in the fixture, with the holder of the
    /// host's lock where the row takes it.
    words: fn(&Fixture) -> (Vec<OsString>, Option<std::fs::File>),
    /// The texts the run writes to standard output, in order.
    lines: fn(&Fixture) -> Vec<Line>,
    /// What the run writes to standard error beside its receipts' lines.
    err: fn(&Fixture, &[OsString]) -> Vec<u8>,
}

/// The words of `names`, an episode of one profile or a campaign of more, with the stand-in of
/// [`CALLS`] as the `--aws` command.
fn calling(fixture: &Fixture, names: &[&str]) -> Vec<OsString> {
    let mut inputs = Inputs::base();
    inputs.names = names
        .iter()
        .map(|name| kestrike_tools::json::Text::from(*name))
        .collect();
    let mut args = table_args(fixture, &inputs);
    let aws = fixture.at("aws-calls");
    let word = kestrike_tools::json::Text::from_os(aws.as_os_str());
    let quoted = kestrike_tools::shell::join([&word]);
    crate::fis_support::entered::spelled(&mut args, "--aws", quoted.to_os().expect("a path"));
    args
}

fn undescribed(profile: &str) -> Line {
    let line = format!("{profile}: INCONCLUSIVE: the volumes could not be described\n");
    (true, line.into_bytes())
}

/// The lines of a campaign of `chosen`: each profile's verdict or its unrun line in the file's
/// order, then the matrix line.
fn campaigned(chosen: &[&str]) -> Vec<Line> {
    let mut lines: Vec<Line> = PROFILES
        .iter()
        .map(|name| {
            if chosen.contains(name) {
                undescribed(name)
            } else {
                let line = format!("- {name}: unrun; this host is not provisioned for it\n");
                (false, line.into_bytes())
            }
        })
        .collect();
    let unrun = PROFILES.len() - chosen.len();
    let matrix = format!("- the matrix credits only with every profile HELD; {unrun} unrun\n");
    lines.push((false, matrix.into_bytes()));
    lines
}

/// `parts` joined, each path as its bytes.
fn joined(parts: &[&std::ffi::OsStr]) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    parts
        .iter()
        .flat_map(|part| part.as_bytes())
        .copied()
        .collect()
}

fn silent(_: &Fixture, _: &[OsString]) -> Vec<u8> {
    Vec::new()
}

fn unlocked(words: Vec<OsString>) -> (Vec<OsString>, Option<std::fs::File>) {
    (words, None)
}

const LOCK: (&str, &str) = ("fis.lock", "");

/// The rows. `refused` and `uncaught` write nothing to standard output. `campaign` runs the
/// first and the third profile, so an unrun line stands between its two verdicts, and
/// `unrun-first` runs the second and the third, so its first line is an unrun line. `signalled`
/// stores SIGTERM in the tool's record ahead of the run and sends no signal.
const ROWS: [Row; 10] = [
    Row {
        name: "help",
        code: 0,
        episodes: &[],
        calls: false,
        custody: &[],
        words: |_| unlocked(vec![OsString::from("--help")]),
        lines: |_| {
            vec![(
                false,
                kestrike_tools::fis_controller::HELP.as_bytes().to_vec(),
            )]
        },
        err: silent,
    },
    Row {
        name: "refused",
        code: 2,
        episodes: &[],
        calls: false,
        custody: &[],
        words: |_| unlocked(vec![OsString::from("sweep")]),
        lines: |_| Vec::new(),
        err: |_, words| {
            let environ = std::env::vars_os().collect();
            match kestrike_tools::fis_controller::read(&tree(), &environ, words) {
                kestrike_tools::args::Parsed::Refused { text, .. } => text.into_bytes(),
                _ => panic!("the reader refuses the words"),
            }
        },
    },
    Row {
        name: "uncaught",
        code: 1,
        episodes: &[],
        calls: false,
        custody: &[],
        words: |fixture| {
            let mut args = table_args(fixture, &Inputs::base());
            let nested = fixture
                .scratch
                .file("nested.json", "[".repeat(992).as_bytes());
            crate::fis_support::entered::spelled(&mut args, "--manifest", nested.into());
            unlocked(args)
        },
        lines: |_| Vec::new(),
        err: |_, _| {
            b"fis-controller: RecursionError: an array or an object is nested 992 deep at byte 991\n"
                .to_vec()
        },
    },
    Row {
        name: "rejected",
        code: 2,
        episodes: &[],
        calls: false,
        custody: &[LOCK],
        words: |fixture| unlocked(table_args(fixture, &Inputs::changed(&[UNDECLARED]))),
        lines: |_| {
            let line = "rejected input: Rejected: no FIS profile 'undeclared'\n";
            vec![(false, line.as_bytes().to_vec())]
        },
        err: silent,
    },
    Row {
        name: "held-marker",
        code: 4,
        episodes: &[],
        calls: false,
        custody: &[("fis-old.json", "junk"), LOCK],
        words: |fixture| {
            super::entry::plant(fixture, &[("fis-old.json", "junk")]);
            unlocked(table_args(fixture, &Inputs::base()))
        },
        lines: |fixture| {
            use std::ffi::OsStr;
            let custody = fixture.at("custody");
            let marker = custody.join("fis-old.json");
            let mut held = marker.into_os_string();
            held.push(" (unreadable)");
            let listed = kestrike_tools::json::Text::from_os(&held).repr();
            let line = joined(&[
                OsStr::new("custody held on this host: ["),
                OsStr::new(&listed),
                OsStr::new("]; contain the groups and remove their markers under "),
                custody.as_os_str(),
                OsStr::new(" before any FIS profile runs here\n"),
            ]);
            vec![(false, line)]
        },
        err: silent,
    },
    Row {
        name: "held-lock",
        code: 4,
        episodes: &[],
        calls: false,
        custody: &[LOCK],
        words: |fixture| {
            let custody = super::entry::plant(fixture, &[]);
            let lock = std::fs::File::create(custody.join("fis.lock")).expect("the lock opens");
            lock.lock().expect("the lock is taken");
            (table_args(fixture, &Inputs::base()), Some(lock))
        },
        lines: |fixture| {
            use std::ffi::OsStr;
            let lock = fixture.at("custody").join("fis.lock");
            let line = joined(&[
                OsStr::new("another sweep or FIS controller holds this host through "),
                lock.as_os_str(),
                OsStr::new("\n"),
            ]);
            vec![(false, line)]
        },
        err: silent,
    },
    Row {
        name: "verdict",
        code: 1,
        episodes: &["fis-read-latency"],
        calls: true,
        custody: &[LOCK],
        words: |fixture| unlocked(calling(fixture, &["fis-read-latency"])),
        lines: |_| vec![undescribed("fis-read-latency")],
        err: silent,
    },
    Row {
        name: "campaign",
        code: 1,
        episodes: &["fis-read-latency", "fis-pause"],
        calls: true,
        custody: &[LOCK],
        words: |fixture| unlocked(calling(fixture, &["fis-read-latency", "fis-pause"])),
        lines: |_| campaigned(&["fis-read-latency", "fis-pause"]),
        err: silent,
    },
    Row {
        name: "unrun-first",
        code: 1,
        episodes: &["fis-write-latency", "fis-pause"],
        calls: true,
        custody: &[LOCK],
        words: |fixture| unlocked(calling(fixture, &["fis-write-latency", "fis-pause"])),
        lines: |_| campaigned(&["fis-write-latency", "fis-pause"]),
        err: silent,
    },
    Row {
        name: "signalled",
        code: 5,
        episodes: &["fis-read-latency"],
        calls: false,
        custody: &[LOCK],
        words: |fixture| {
            use kestrike_tools::host_stop::{DELIVERED, Signal};
            DELIVERED.deliver(Signal::Terminate);
            unlocked(calling(fixture, &["fis-read-latency"]))
        },
        lines: |_| {
            let line =
                "fis-read-latency: INCONCLUSIVE: the controller was interrupted by signal 15\n";
            vec![(true, line.as_bytes().to_vec())]
        },
        err: silent,
    },
];

/// What the run of `row` leaves where `sink` takes the first `taken` of the row's lines and
/// fails the write of the next. `control` holds the receipts of the row's control by name.
fn expected(
    row: &Row,
    fixture: &Fixture,
    words: &[OsString],
    sink: Sink,
    taken: usize,
    control: &[(OsString, Vec<u8>)],
) -> Rooted {
    let lines = (row.lines)(fixture);
    let whole = taken == lines.len();
    let text = |lines: &[Line]| -> Vec<u8> {
        let texts = lines.iter().map(|(_, line)| line.as_slice());
        texts.collect::<Vec<_>>().concat()
    };
    let lined = lines[..taken]
        .iter()
        .filter(|(verdict, _)| *verdict)
        .count();
    let ended = lined + usize::from(!whole && lines[taken].0);
    let named = |profile: &str| {
        OsString::from(if row.episodes.len() > 1 {
            format!("fis-{profile}-e1-{profile}.json")
        } else {
            format!("fis-{profile}-e1.json")
        })
    };
    let mut err = Vec::new();
    for profile in &row.episodes[..lined] {
        let receipt = fixture.at("artifacts").join(named(profile));
        let shown = kestrike_tools::json::Text::from_os(receipt.as_os_str());
        err.extend(format!("receipt: {shown}\n").into_bytes());
    }
    if whole {
        err.extend((row.err)(fixture, words));
    } else {
        let failed = format!("fis-controller: standard output: {}\n", sink.error());
        err.extend(failed.into_bytes());
    }
    let mut receipts: Vec<(OsString, Vec<u8>)> = row.episodes[..ended]
        .iter()
        .map(|profile| {
            let name = named(profile);
            let held = control.iter().find(|(held, _)| *held == name);
            let receipt = held.map_or_else(
                || b"the control left no such receipt".to_vec(),
                |(_, receipt)| receipt.clone(),
            );
            (name, receipt)
        })
        .collect();
    receipts.sort();
    Rooted {
        code: if whole { row.code } else { 120 },
        out: match sink {
            Sink::Writable => text(&lines),
            Sink::Sealed(_) => text(&lines[..taken]),
            _ => Vec::new(),
        },
        err,
        records: match sink {
            Sink::Records { .. } => lines.iter().map(|(_, line)| line.clone()).collect(),
            _ => Vec::new(),
        },
        receipts,
        custody: row
            .custody
            .iter()
            .map(|(name, held)| (OsString::from(name), held.as_bytes().to_vec()))
            .collect(),
        calls: if row.calls {
            b"ec2 describe-volumes\n".repeat(ended)
        } else {
            Vec::new()
        },
    }
}

/// The names in `directory`, sorted.
fn names(directory: &std::path::Path) -> Vec<OsString> {
    let entries = std::fs::read_dir(directory).expect("the directory lists");
    let mut names: Vec<OsString> = entries
        .map(|entry| entry.expect("the entry reads").file_name())
        .collect();
    names.sort();
    names
}

/// The names a row's setup and its run add to the fixture's directory.
const MADE: [&str; 8] = [
    "artifacts",
    "calls.log",
    "custody",
    "fis-profiles.json",
    "nested.json",
    "operator.json",
    "standard-error",
    "standard-output",
];

/// Removes from the fixture's directory each entry that `kept` does not name, so the next run
/// starts where this one did. The entries that `kept` names are not read.
///
/// # Panics
///
/// Before it removes an entry that [`MADE`] does not name, that is neither a regular file nor a
/// directory, or that is a directory holding anything but regular files; and where the names
/// left differ from `kept`.
fn cleared(fixture: &Fixture, kept: &[OsString]) {
    let top = fixture.scratch.path();
    let regular = |path: &std::path::Path| {
        let status = std::fs::symlink_metadata(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        status.file_type()
    };
    let removed = |path: &std::path::Path, result: std::io::Result<()>| {
        result.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    };
    for name in names(top) {
        if kept.contains(&name) {
            continue;
        }
        assert!(
            MADE.iter().any(|made| name == *made),
            "the run left {name:?}"
        );
        let path = top.join(&name);
        if regular(&path).is_dir() {
            for inner in names(&path) {
                let inner = path.join(inner);
                assert!(regular(&inner).is_file(), "{}", inner.display());
                removed(&inner, std::fs::remove_file(&inner));
            }
            removed(&path, std::fs::remove_dir(&path));
        } else {
            assert!(regular(&path).is_file(), "{}", path.display());
            removed(&path, std::fs::remove_file(&path));
        }
    }
    assert_eq!(names(top), kept, "the fixture's directory holds its names");
}

/// One window, a child the case starts and holds, runs the tool's root on each row of [`ROWS`]
/// under each [`Sink`], on one fixture from which the case removes what each run made.
/// [`Sink::Writable`] is the control: the file holds the row's lines. Under [`Sink::Records`]
/// the run is the control's and each line reaches descriptor 1 as one write. Under a sink that
/// fails a write, a row that writes a line exits 120 with the write's error as its last line on
/// standard error; the receipts, the calls and the custody directory are those that stood when
/// the write failed, so a campaign runs no profile behind it. A row that writes nothing to
/// standard output is the control's run under every sink. The row `campaign` also runs with a
/// socket whose send buffer its records pass, and with a sink that takes its lines up to an
/// unrun line and up to the matrix line.
#[test]
fn the_tool_s_root_exits_120_where_descriptor_1_takes_no_write() {
    use std::ffi::OsStr;
    let name = "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_1_takes_no_write";
    if role().is_none() {
        let lent = crate::fis_support::Folder::new("tool-out-lent");
        let mappings = crate::fis_support::process::mappings_text();
        let mappings = lent.file("mappings", mappings.as_bytes());
        let env = [
            (
                "KESTRIKE_HARDWARE_PLATFORM",
                OsStr::new(crate::fis_support::process::PLATFORM),
            ),
            ("KESTRIKE_MAPPINGS", mappings.as_os_str()),
        ];
        passed("streams", &window_with_paths(name, "streams", &[], &env));
        return;
    }
    assert!(
        ignores(libc::SIGPIPE),
        "the window ignores SIGPIPE, so a write to a pipe with no reader returns its error"
    );
    let fixture = Fixture::new("tool-out");
    crate::restart::executable(&fixture.at("aws-calls"), CALLS);
    let kept = names(fixture.scratch.path());
    for row in &ROWS {
        let lines = (row.lines)(&fixture);
        let count = lines.len();
        let length =
            |taken: usize| -> usize { lines[..taken].iter().map(|(_, line)| line.len()).sum() };
        let mut arms = vec![
            (Sink::Writable, count),
            (Sink::Records { tight: false }, count),
            (Sink::ReadOnly, 0),
            (Sink::Full, 0),
            (Sink::Gone, 0),
        ];
        if row.name == "campaign" {
            arms.extend([
                (Sink::Records { tight: true }, count),
                (Sink::Sealed(length(1)), 1),
                (Sink::Sealed(length(count - 1)), count - 1),
            ]);
        }
        let mut control: Option<Vec<(OsString, Vec<u8>)>> = None;
        for (sink, taken) in arms {
            let (words, holder) = (row.words)(&fixture);
            let ran = rooted(&fixture, sink, &words);
            drop(holder);
            cleared(&fixture, &kept);
            let receipts = control.as_deref().unwrap_or(&ran.receipts);
            let wanted = expected(row, &fixture, &words, sink, taken, receipts);
            assert_eq!(ran, wanted, "{} under {sink:?}", row.name);
            control.get_or_insert(ran.receipts);
        }
    }
}
