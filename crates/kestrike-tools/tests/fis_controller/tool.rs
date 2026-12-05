use std::ffi::OsString;

use std::time::{Duration, Instant};

use kestrike_tools::json::Value;
use kestrike_tools::tools::fis_controller::{reported, run};

use crate::fis_support::entered::{enter, table_args};
use crate::fis_support::process::{Fixture, LIMIT, Run, volume};
use crate::fis_support::role_aws::object;
use crate::fis_support::window::{ignores, passed, role, window};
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
        call("entry")?,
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
    let entry = "        || entry(top, args, &environ, &mut out, &mut err, &DELIVERED),\n";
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

/// Puts `file` at `descriptor` of this process and returns a copy of the descriptor that stood
/// there.
fn placed(file: &impl std::os::fd::AsRawFd, descriptor: i32) -> std::os::fd::OwnedFd {
    use std::os::fd::FromRawFd;
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` and `dup2` take descriptors by value. The copy is a
    // new descriptor that the returned value alone owns, and `file` outlives the `dup2`.
    unsafe {
        let saved = libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, 3);
        assert!(saved >= 0, "fcntl: {}", std::io::Error::last_os_error());
        let saved = std::os::fd::OwnedFd::from_raw_fd(saved);
        let placed = libc::dup2(file.as_raw_fd(), descriptor);
        assert_eq!(
            placed,
            descriptor,
            "dup2: {}",
            std::io::Error::last_os_error()
        );
        saved
    }
}

/// Puts `saved` back at `descriptor` of this process.
fn restored(saved: &std::os::fd::OwnedFd, descriptor: i32) {
    use std::os::fd::AsRawFd;
    // SAFETY: `dup2` takes two descriptors by value, and `saved` outlives the call.
    let placed = unsafe { libc::dup2(saved.as_raw_fd(), descriptor) };
    assert_eq!(
        placed,
        descriptor,
        "dup2: {}",
        std::io::Error::last_os_error()
    );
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
    let saved = (role == "read-only").then(|| placed(&null, 2));
    let code = run(&tree(), &words);
    drop(std::panic::take_hook());
    if let Some(saved) = saved {
        restored(&saved, 2);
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

/// What one run of the root left: its code, the bytes that reached descriptor 1 and
/// descriptor 2, the records a datagram socket at descriptor 1 took, each file of the artifacts
/// directory and the custody directory's list.
#[derive(Debug, PartialEq, Eq)]
struct Rooted {
    code: u8,
    out: String,
    err: String,
    records: Vec<String>,
    receipts: Vec<(String, String)>,
    custody: Vec<String>,
}

/// The states of descriptor 1, each with the error its write returns. `records` is a datagram
/// socket, which takes every write and keeps each as one record.
const STATES: [(&str, Option<&str>); 5] = [
    ("writable", None),
    ("records", None),
    ("read-only", Some("Bad file descriptor (os error 9)")),
    ("full", Some("No space left on device (os error 28)")),
    ("gone", Some("Broken pipe (os error 32)")),
];

/// Runs the tool's root on `words` with descriptor 1 in `state` and descriptor 2 on a file of
/// `fixture`, then puts both descriptors back. `out` is what the file `standard-output` holds,
/// which `writable` opens for writing and `read-only` for reading.
fn rooted(fixture: &Fixture, state: &str, words: &[OsString]) -> Rooted {
    use std::os::fd::OwnedFd;
    let sink = fixture.scratch.file("standard-output", b"");
    let errors = fixture.scratch.file("standard-error", b"");
    let append = |path: &std::path::Path| {
        let opened = std::fs::OpenOptions::new().append(true).open(path);
        OwnedFd::from(opened.expect("the file opens for writing"))
    };
    let mut taker = None;
    let target = match state {
        "writable" => append(&sink),
        "read-only" => OwnedFd::from(std::fs::File::open(&sink).expect("the file opens")),
        "full" => OwnedFd::from(super::entry::full_device()),
        "gone" => {
            let (reader, writer) = std::io::pipe().expect("the pipe is made");
            drop(reader);
            OwnedFd::from(writer)
        }
        "records" => {
            let (giver, other) =
                std::os::unix::net::UnixDatagram::pair().expect("the socket pair is made");
            taker = Some(other);
            OwnedFd::from(giver)
        }
        other => panic!("no state {other}"),
    };
    let saved = (placed(&target, 1), placed(&append(&errors), 2));
    let code = run(&tree(), words);
    restored(&saved.0, 1);
    restored(&saved.1, 2);
    drop(std::panic::take_hook());
    drop(target);
    let read = |path: &std::path::Path| {
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let mut records = Vec::new();
    if let Some(taker) = taker {
        taker.set_nonblocking(true).expect("the socket is set");
        let mut record = vec![0; 1 << 16];
        loop {
            match taker.recv(&mut record) {
                Ok(length) => records.push(String::from_utf8_lossy(&record[..length]).into_owned()),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("the socket reads: {error}"),
            }
        }
    }
    let (artifacts, custody) = (fixture.at("artifacts"), fixture.at("custody"));
    let listed = |directory: &std::path::Path| {
        if directory.is_dir() {
            listing(directory)
        } else {
            Vec::new()
        }
    };
    Rooted {
        code,
        out: read(&sink),
        err: read(&errors),
        records,
        receipts: listed(&artifacts)
            .into_iter()
            .map(|name| (name.clone(), read(&artifacts.join(&name))))
            .collect(),
        custody: listed(&custody),
    }
}

/// The words of `row` on `fixture`, with what the row plants first, and the holder of the host's
/// lock where the row takes it.
fn row_words(fixture: &Fixture, row: &str) -> (Vec<OsString>, Option<std::fs::File>) {
    let custody = fixture.at("custody");
    let mut holder = None;
    let words = match row {
        "help" => vec![OsString::from("--help")],
        "refused" => vec![OsString::from("sweep")],
        "uncaught" => {
            let mut args = table_args(fixture, &Inputs::base());
            let nested = fixture
                .scratch
                .file("nested.json", "[".repeat(992).as_bytes());
            crate::fis_support::entered::spelled(&mut args, "--manifest", nested.into());
            args
        }
        "rejected" => table_args(fixture, &Inputs::changed(&[UNDECLARED])),
        "held-marker" => {
            std::fs::create_dir(&custody).expect("the custody directory is made");
            std::fs::write(custody.join("fis-old.json"), "junk").expect("the marker is planted");
            table_args(fixture, &Inputs::base())
        }
        "held-lock" => {
            std::fs::create_dir(&custody).expect("the custody directory is made");
            let lock = std::fs::File::create(custody.join("fis.lock")).expect("the lock opens");
            lock.lock().expect("the lock is taken");
            holder = Some(lock);
            table_args(fixture, &Inputs::base())
        }
        "verdict" | "signalled" => super::entry::undescribed(fixture),
        "campaign" => {
            let mut args = super::entry::undescribed(fixture);
            let aws = args
                .iter()
                .position(|word| word == "--aws")
                .map(|at| args[at + 1].clone())
                .expect("the words name --aws");
            let mut inputs = Inputs::base();
            inputs.names = ["fis-read-latency", "fis-write-latency"]
                .map(kestrike_tools::json::Text::from)
                .to_vec();
            args = table_args(fixture, &inputs);
            crate::fis_support::entered::spelled(&mut args, "--aws", aws);
            args
        }
        other => panic!("no row {other}"),
    };
    (words, holder)
}

/// The rows, each with the root's code and the start of its standard output where descriptor 1
/// takes every write. The rows `refused` and `uncaught` write nothing to standard output.
const ROWS: [(&str, u8, &str); 9] = [
    (
        "help",
        0,
        "usage: fis-controller [-h] {episode,campaign} ...\n",
    ),
    ("refused", 2, ""),
    ("uncaught", 1, ""),
    (
        "rejected",
        2,
        "rejected input: Rejected: no FIS profile 'undeclared'\n",
    ),
    ("held-marker", 4, "custody held on this host: ["),
    (
        "held-lock",
        4,
        "another sweep or FIS controller holds this host through ",
    ),
    (
        "verdict",
        1,
        "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n",
    ),
    (
        "campaign",
        1,
        "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n\
         fis-write-latency: INCONCLUSIVE: the volumes could not be described\n\
         - fis-pause: unrun; this host is not provisioned for it\n",
    ),
    (
        "signalled",
        5,
        "fis-read-latency: INCONCLUSIVE: the controller was interrupted by signal 15\n",
    ),
];

/// One window, a child the case starts and holds, runs the tool's root on each row of [`ROWS`]
/// under each state of [`STATES`], on one fixture a row, which each run leaves as it found it.
/// `writable` is the control: the file at descriptor 1 holds the row's lines. Under `records` the
/// run is the control's, and each line reaches descriptor 1 as one write, the help as one. Under
/// a state whose write fails, a row that writes a line exits 120 with the write's error as its one
/// line on standard error; its receipt and its custody directory are the control's, and a campaign
/// runs no profile behind the failed line. A row that writes nothing to standard output is the
/// control's run under every state.
#[test]
fn the_tool_s_root_exits_120_where_descriptor_1_takes_no_write() {
    use kestrike_tools::host_stop::{DELIVERED, Signal};
    let name = "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_1_takes_no_write";
    if role().is_none() {
        let lent = Fixture::new("tool-out-lent");
        let mappings = lent.at("mappings");
        let env = [
            (
                "KESTRIKE_HARDWARE_PLATFORM",
                crate::fis_support::process::PLATFORM,
            ),
            (
                "KESTRIKE_MAPPINGS",
                mappings.to_str().expect("the scratch path is UTF-8"),
            ),
        ];
        passed("streams", &window(name, "streams", &[], &env));
        return;
    }
    assert!(
        ignores(libc::SIGPIPE),
        "the window ignores SIGPIPE, so a write to a pipe with no reader returns its error"
    );
    for (row, code, start) in ROWS {
        let fixture = Fixture::new(&format!("tool-out-{row}"));
        let kept = listing(fixture.scratch.path());
        let mut control: Option<Rooted> = None;
        for (state, error) in STATES {
            if row == "signalled" {
                DELIVERED.deliver(Signal::Terminate);
            }
            let (words, holder) = row_words(&fixture, row);
            let ran = rooted(&fixture, state, &words);
            drop(holder);
            for made in listing(fixture.scratch.path()) {
                if kept.contains(&made) {
                    continue;
                }
                let path = fixture.at(made.trim_end_matches('/'));
                let removed = if made.ends_with('/') {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                removed.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
            let shown = format!("{row} under {state}");
            let Some(control) = &control else {
                assert_eq!(ran.code, code, "{shown}: {ran:?}");
                assert!(ran.out.starts_with(start), "{shown}: {ran:?}");
                assert_eq!(ran.out.is_empty(), start.is_empty(), "{shown}: {ran:?}");
                assert!(
                    ran.out.is_empty() || ran.out.ends_with('\n'),
                    "{shown}: {ran:?}"
                );
                assert_eq!(ran.records, Vec::<String>::new(), "{shown}");
                control = Some(ran);
                continue;
            };
            let wrote = !control.out.is_empty();
            let lines: Vec<String> = match row {
                "help" => vec![control.out.clone()],
                _ => control
                    .out
                    .split_inclusive('\n')
                    .map(str::to_owned)
                    .collect(),
            };
            let expected = match error {
                None => Rooted {
                    code: control.code,
                    out: String::new(),
                    err: control.err.clone(),
                    records: lines,
                    receipts: control.receipts.clone(),
                    custody: control.custody.clone(),
                },
                Some(error) if wrote => Rooted {
                    code: 120,
                    out: String::new(),
                    err: format!("fis-controller: standard output: {error}\n"),
                    records: Vec::new(),
                    receipts: control.receipts.iter().take(1).cloned().collect(),
                    custody: control.custody.clone(),
                },
                Some(_) => Rooted {
                    code: control.code,
                    out: String::new(),
                    err: control.err.clone(),
                    records: Vec::new(),
                    receipts: control.receipts.clone(),
                    custody: control.custody.clone(),
                },
            };
            assert_eq!(ran, expected, "{shown}");
        }
        let control = control.expect("the control ran");
        let receipts = match row {
            "verdict" | "signalled" => 1,
            "campaign" => 2,
            _ => 0,
        };
        assert_eq!(control.receipts.len(), receipts, "{row}: {control:?}");
    }
}
