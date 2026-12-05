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

/// Names the count of the words the window's run of the root takes; the word at each place
/// stands in the variable of this name with the place behind it.
const WORDS: &str = "KESTRIKE_FIS_WINDOW_WORDS";

/// Puts a descriptor opened for reading alone at descriptor 2 of this process and returns a
/// copy of the descriptor that stood there.
fn read_only_standard_error() -> std::os::fd::OwnedFd {
    use std::os::fd::{AsRawFd, FromRawFd};
    let null = std::fs::File::open("/dev/null").expect("the null device opens for reading");
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` and `dup2` take descriptors by value. The copy is a
    // new descriptor that the returned value alone owns, and `null` outlives the `dup2`.
    unsafe {
        let saved = libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 3);
        assert!(saved >= 0, "fcntl: {}", std::io::Error::last_os_error());
        let saved = std::os::fd::OwnedFd::from_raw_fd(saved);
        let placed = libc::dup2(null.as_raw_fd(), 2);
        assert_eq!(placed, 2, "dup2: {}", std::io::Error::last_os_error());
        saved
    }
}

/// Each window is a child of the case that runs the tool's root on an episode whose `--aws`
/// names no file. The window `read-only` runs it with descriptor 2 opened for reading alone, so
/// each write of standard error fails with `EBADF`; the window `writable` is the control.
#[test]
fn the_tool_s_root_exits_120_where_descriptor_2_takes_no_write() {
    use std::os::fd::AsRawFd;
    let name = "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_2_takes_no_write";
    let verdict = "fis-read-latency: INCONCLUSIVE: the volumes could not be described\n";
    let rejected = "rejected input: OSError: [Errno 9] Bad file descriptor\n";
    let Some(role) = role() else {
        for (role, code) in [("writable", 1), ("read-only", 120)] {
            let fixture = Fixture::new(&format!("tool-err-{role}"));
            let mut args = table_args(&fixture, &Inputs::base());
            let absent = fixture.at("no-such-aws");
            let quoted = kestrike_tools::shell::join([&kestrike_tools::json::Text::from_os(
                absent.as_os_str(),
            )]);
            crate::fis_support::entered::spelled(
                &mut args,
                "--aws",
                quoted.to_os().expect("a path"),
            );
            let count = args.len().to_string();
            let mappings = fixture.at("mappings");
            let mut env = vec![
                (WORDS.to_owned(), count),
                (
                    "KESTRIKE_HARDWARE_PLATFORM".to_owned(),
                    crate::fis_support::process::PLATFORM.to_owned(),
                ),
                (
                    "KESTRIKE_MAPPINGS".to_owned(),
                    mappings.to_str().expect("a UTF-8 path").to_owned(),
                ),
            ];
            for (at, word) in args.iter().enumerate() {
                let word = word.to_str().expect("a UTF-8 word").to_owned();
                env.push((format!("{WORDS}_{at}"), word));
            }
            let env: Vec<(&str, &str)> = env
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let output = window(name, role, &[], &env);
            passed(role, &output);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stdout.contains(&format!("the root returned {code}\n")),
                "{role}: {stdout}{stderr}"
            );
            assert!(stdout.contains(verdict), "{role}: {stdout}");
            assert_eq!(stdout.contains(rejected), code == 120, "{role}: {stdout}");
            assert_eq!(stderr.contains("receipt: "), code == 1, "{role}: {stderr}");
            assert!(
                fixture
                    .at("artifacts/fis-fis-read-latency-e1.json")
                    .is_file(),
                "{role}: the receipt is written"
            );
        }
        return;
    };
    let word = |name: &str| std::env::var_os(name).expect("the window's words are named");
    let count: usize = word(WORDS)
        .to_str()
        .and_then(|count| count.parse().ok())
        .expect("a count");
    let words: Vec<OsString> = (0..count)
        .map(|at| word(&format!("{WORDS}_{at}")))
        .collect();
    let saved = (role == "read-only").then(read_only_standard_error);
    let code = run(&tree(), &words);
    drop(std::panic::take_hook());
    if let Some(saved) = saved {
        // SAFETY: `dup2` takes two descriptors by value, and `saved` outlives the call.
        let placed = unsafe { libc::dup2(saved.as_raw_fd(), 2) };
        assert_eq!(placed, 2, "dup2: {}", std::io::Error::last_os_error());
    }
    println!("the root returned {code}");
}
