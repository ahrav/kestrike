use std::path::PathBuf;

use serde_json::Value;

use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};

const UNIT: &str = include_str!("../kestrike-reconciler.service");
const CATALOG: &str = include_str!("../../kestrike/src/failover/report/alarms.json");
const CPU_CHECK: &str = include_str!("../../spdk-sys/native/cpu.c");

fn setting<'a>(unit: &'a str, name: &str) -> Result<&'a str, String> {
    let mut values = unit
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| *key == name)
        .map(|(_, value)| value);
    let value = values.next().ok_or(format!("the unit holds no {name}"))?;
    match values.next() {
        None => Ok(value),
        Some(_) => Err(format!("the unit holds {name} twice")),
    }
}

fn restart_delay_us(unit: &str) -> Result<u64, String> {
    let delay = setting(unit, "RestartSec")?;
    let plain = !delay.is_empty() && delay.bytes().all(|digit| digit.is_ascii_digit());
    let seconds = plain.then(|| delay.parse::<u64>().ok()).flatten();
    seconds
        .and_then(|seconds| seconds.checked_mul(1_000_000))
        .ok_or(format!("RestartSec={delay} is no count of seconds"))
}

fn absent_window_us(catalog: &str) -> Result<u64, String> {
    let catalog: Value = serde_json::from_str(catalog).map_err(|error| error.to_string())?;
    let rows = catalog["rows"]
        .as_array()
        .ok_or("the catalog holds no rows")?;
    let absent: Vec<&Value> = (rows.iter())
        .filter(|row| row["id"] == "status-absent")
        .collect();
    let [row] = absent[..] else {
        return Err(format!("{} rows read status-absent", absent.len()));
    };
    if row["source"] != "status" || row["condition"]["op"] != "absent" {
        return Err("status-absent reads no absence of a status".to_owned());
    }
    row["window"]["us"]
        .as_u64()
        .ok_or("status-absent holds no window in microseconds".to_owned())
}

fn restarts_later_than_the_window(unit: &str, catalog: &str) -> Result<bool, String> {
    Ok(restart_delay_us(unit)? > absent_window_us(catalog)?)
}

#[test]
fn the_unit_joins_both_streams_in_one_journal_stream() {
    let streams = |unit: &str| {
        ["StandardOutput", "StandardError"].map(|name| setting(unit, name).map(str::to_owned))
    };
    let joined = [Ok("journal".to_owned()), Ok("inherit".to_owned())];
    assert_eq!(streams(UNIT), joined);
    for line in ["\nStandardOutput=journal\n", "\nStandardError=inherit\n"] {
        assert_ne!(streams(&UNIT.replace(line, "\n")), joined, "{line:?}");
    }
}

#[test]
fn the_unit_restarts_a_run_later_than_the_status_absent_window() {
    assert_eq!(restarts_later_than_the_window(UNIT, CATALOG), Ok(true));
    assert_eq!(
        (restart_delay_us(UNIT), absent_window_us(CATALOG)),
        (Ok(75_000_000), Ok(60_000_000))
    );
    let line = "\nRestartSec=75\n";
    assert_eq!(UNIT.matches(line).count(), 1);
    let delayed = |value: &str| UNIT.replace(line, &format!("\nRestartSec={value}\n"));
    for (delay, later) in [("30", false), ("60", false), ("61", true)] {
        let verdict = restarts_later_than_the_window(&delayed(delay), CATALOG);
        assert_eq!(verdict, Ok(later), "RestartSec={delay}");
    }
    for unread in ["75s", "1min 15s", "", "-75", " 75", "18446744073709551615"] {
        let verdict = restarts_later_than_the_window(&delayed(unread), CATALOG);
        assert!(verdict.is_err(), "RestartSec={unread}: {verdict:?}");
    }
    let twice = UNIT.replace(line, "\nRestartSec=75\nRestartSec=90\n");
    let absent = UNIT.replace(line, "\n");
    for unit in [twice, absent] {
        assert!(restarts_later_than_the_window(&unit, CATALOG).is_err());
    }
    let window = "\"window\": {\"us\": 60000000}";
    assert_eq!(CATALOG.matches(window).count(), 1);
    let raised = CATALOG.replace(window, "\"window\": {\"us\": 80000000}");
    assert_eq!(restarts_later_than_the_window(UNIT, &raised), Ok(false));
}

#[test]
fn the_unit_starts_a_command_line_that_parses_as_run() {
    let words: Vec<String> = setting(UNIT, "ExecStart")
        .unwrap()
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect();
    let config = PathBuf::from("/etc/kestrike-reconciler/config.json");
    assert_eq!(parse(&words), Ok(Command::Run { config }), "{words:?}");
}

#[test]
fn the_unit_restarts_every_exit_but_the_four_that_wait_for_an_operator() {
    assert_eq!(setting(UNIT, "Restart"), Ok("always"));
    let kept: Vec<Result<u8, _>> = setting(UNIT, "RestartPreventExitStatus")
        .unwrap()
        .split_whitespace()
        .map(str::parse::<u8>)
        .collect();
    let refused: Vec<&str> = CPU_CHECK
        .lines()
        .filter_map(|line| line.strip_prefix("#define SPDK_SYS_CPU_REFUSED "))
        .collect();
    assert_eq!(refused, ["126"], "the CPU check's one status");
    let waiting = [Ok(EXIT_CONFIG), Ok(EXIT_WITHDRAWN), Ok(EXIT_STATE), Ok(126)];
    assert_eq!(kept, waiting);
}

#[test]
fn check_and_install_take_their_optional_words_in_any_order_and_each_at_most_once() {
    let digest = "ab".repeat(32);
    let parsed = |tail: &[&str]| {
        let head = ["check", "--config", "/c", "--candidate", "/n"];
        let words: Vec<String> = head
            .iter()
            .chain(tail)
            .map(|word| (*word).to_owned())
            .collect();
        parse(&words)
    };
    let host = |number| kestrike::failover::records::Host::new(number).unwrap();
    let words = |prior: Option<&str>, retire: &[u64], uncompared| crate::check::Words {
        prior: prior.map(|path| crate::check::Prior {
            path: PathBuf::from(path),
            sha256: digest.clone(),
        }),
        retire: retire.iter().copied().map(host).collect(),
        uncompared,
    };
    let checked = |prior: Option<&str>, retire: &[u64], uncompared| {
        Ok(Command::Check {
            config: PathBuf::from("/c"),
            candidate: PathBuf::from("/n"),
            words: words(prior, retire, uncompared),
        })
    };
    assert_eq!(parsed(&[]), checked(None, &[], false));
    let kept = [
        "--prior-sha256",
        &digest,
        "--retire",
        "13",
        "--prior",
        "/k",
        "--retire",
        "7",
    ];
    assert_eq!(parsed(&kept), checked(Some("/k"), &[13, 7], false));
    assert_eq!(
        parsed(&["--retire", "13", "--uncompared"]),
        checked(None, &[13], true)
    );
    let upper = digest.to_uppercase();
    let refused: [&[&str]; 14] = [
        &["--prior"],
        &["--prior", "/k"],
        &["--prior-sha256", &digest],
        &["--prior", "/k", "--prior-sha256", &upper],
        &["--prior", "/k", "--prior-sha256", &digest, "--prior", "/k"],
        &["--prior", "/k", "--prior-sha256", &digest, "--uncompared"],
        &["--uncompared", "--prior", "/k", "--prior-sha256", &digest],
        &["--retire"],
        &["--retire", "0"],
        &["--retire", "+13"],
        &["--retire", "13 "],
        &["--retire", "18446744073709551616"],
        &["--retire", "13", "--retire", "13"],
        &["--uncompared", "--uncompared"],
    ];
    for tail in refused {
        assert!(parsed(tail).is_err(), "{tail:?}");
    }
    let install = |words: &[&str]| {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        parse(&words)
    };
    let head = [
        "install",
        "--config",
        "/c",
        "--candidate",
        "/n",
        "--sha256",
        &digest,
        "--lock",
        "/l",
    ];
    let whole = [&head[..], &["--directory", "/d", "--retire", "13"]].concat();
    let expected = Command::Install {
        config: PathBuf::from("/c"),
        candidate: PathBuf::from("/n"),
        sha256: digest.clone(),
        lock: PathBuf::from("/l"),
        directory: PathBuf::from("/d"),
        words: words(None, &[13], false),
    };
    assert_eq!(install(&whole), Ok(expected));
    let short = [&head[..7], &["--lock", "/l", "--directory", "/d"]].concat();
    let mut wrong = short.clone();
    wrong[6] = "abc";
    for refused in [
        &head[..],
        &wrong[..],
        &[&head[..], &["--directory"]].concat()[..],
    ] {
        assert!(install(refused).is_err(), "{refused:?}");
    }
    assert!(install(&short).is_ok());
}

#[test]
fn an_argument_that_holds_a_control_character_is_refused_and_not_printed() {
    let forged = "/etc/kestrike\ntick=1 zone=1 /config.json";
    let digest = "ab".repeat(32);
    let lines = [
        vec!["run", "--config", forged],
        vec!["init", "--config", "/etc/kestrike\u{1b}[2K/config.json"],
        vec!["check", "--config", "/etc/c.json", "--candidate", forged],
        vec![
            "check",
            "--config",
            "/etc/c.json",
            "--candidate",
            "/etc/d.json",
            "--prior",
            forged,
        ],
        vec![
            "install",
            "--config",
            "/etc/c.json",
            "--candidate",
            "/etc/d.json",
            "--sha256",
            digest.as_str(),
            "--lock",
            forged,
            "--directory",
            "/etc/directory.json",
        ],
    ];
    for line in lines {
        let args: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        let refused = parse(&args).expect_err("the command line is refused");
        assert_eq!(refused, "an argument holds a control character", "{line:?}");
    }
}

/// Each row is a command line that `check` or `install` refuses, with the cause its refusal opens with: the
/// first word that breaks the line and what it breaks. A parser that answers every refused line with one
/// sentence fails each row, and one that names a later word than the first that breaks the order fails the
/// rows of two broken words.
#[test]
fn a_refused_check_or_install_names_the_first_word_that_breaks_its_command_line() {
    let digest = "ab".repeat(32);
    let upper = digest.to_uppercase();
    let check = ["check", "--config", "/c", "--candidate", "/n"];
    let install = [
        &check[1..],
        &["--sha256", &digest, "--lock", "/l", "--directory", "/d"],
    ]
    .concat();
    let install = [&["install"], &install[..]].concat();
    let swapped = [
        &install[..5],
        &["--lock", "/l", "--sha256", &digest, "--directory", "/d"],
    ]
    .concat();
    let mut short = install.clone();
    short[6] = "abc";
    let host = "`--retire` takes a host's number, decimal digits from 1 to 18446744073709551615";
    let rows: [(&[&str], &[&str], &str); 24] = [
        (&check[..1], &[], "`--config` is missing"),
        (&check[..2], &[], "`--config` has no value"),
        (&check[..3], &[], "`--candidate` is missing"),
        (&check[..4], &[], "`--candidate` has no value"),
        (
            &["check", "--candidate", "/n", "--config", "/c"],
            &[],
            "`--candidate` stands where `--config` is expected",
        ),
        (
            &check[..3],
            &["--directory", "/d", "--verbose"],
            "`--directory` stands where `--candidate` is expected",
        ),
        (
            &check,
            &["--verbose"],
            "`--verbose` is none of the optional words",
        ),
        (&check, &["--prior"], "`--prior` has no value"),
        (
            &check,
            &["--prior", "/k"],
            "`--prior` came with no `--prior-sha256`",
        ),
        (
            &check,
            &["--prior-sha256", &digest],
            "`--prior-sha256` came with no `--prior`",
        ),
        (
            &check,
            &["--prior", "/k", "--prior-sha256", &upper, "--verbose"],
            "`--prior-sha256` takes 64 lowercase hexadecimal digits",
        ),
        (
            &check,
            &["--prior", "/k", "--prior-sha256", &digest, "--prior", "/k"],
            "`--prior` is given twice",
        ),
        (
            &check,
            &["--prior-sha256", &digest, "--prior-sha256", &digest],
            "`--prior-sha256` is given twice",
        ),
        (
            &check,
            &["--prior", "/k", "--prior-sha256", &digest, "--uncompared"],
            "`--uncompared` and `--prior` are given together",
        ),
        (&check, &["--retire"], "`--retire` has no value"),
        (&check, &["--retire", "0"], host),
        (&check, &["--retire", "+13"], host),
        (
            &check,
            &["--retire", "13", "--retire", "7", "--retire", "13"],
            "`--retire 13` is given twice",
        ),
        (
            &check,
            &["--uncompared", "--uncompared"],
            "`--uncompared` is given twice",
        ),
        (
            &swapped,
            &[],
            "`--lock` stands where `--sha256` is expected",
        ),
        (
            &short,
            &["--verbose"],
            "`--sha256` takes 64 lowercase hexadecimal digits",
        ),
        (&install[..9], &[], "`--directory` is missing"),
        (&install[..10], &[], "`--directory` has no value"),
        (
            &install,
            &["--sha256", &digest],
            "`--sha256` is none of the optional words",
        ),
    ];
    for (head, tail, cause) in rows {
        let line: Vec<String> = (head.iter().chain(tail))
            .map(|word| (*word).to_owned())
            .collect();
        let refused = parse(&line).expect_err("the command line is refused");
        let expects = "; expected `--config <file> --candidate <file>";
        let (named, expected) = refused.split_once(expects).unwrap_or((&refused, ""));
        assert_eq!(named, cause, "{line:?}");
        let command = format!("which excludes `--prior` after {}", head[0]);
        assert!(expected.ends_with(&command), "{line:?}: {refused}");
    }
}

/// A refused `init`, `run` or `verdict` opens with the first word that breaks its line, as a refused `check`
/// does, and a line with no word says that it holds no command. A parser that answers each of these lines with
/// the words the command expects alone fails every row.
#[test]
fn a_refused_init_run_or_verdict_names_the_word_that_breaks_its_line_and_no_word_is_no_command() {
    let rows: [(&[&str], &str); 6] = [
        (&[], "no command is given"),
        (
            &["run"],
            "`--config` is missing; expected `--config <file>` after run",
        ),
        (
            &["init", "--config"],
            "`--config` has no value; expected `--config <file>` after init",
        ),
        (
            &["verdict", "--help"],
            "`--help` stands where `--config` is expected; expected `--config <file>` after verdict",
        ),
        (
            &["run", "/c", "--config"],
            "`/c` stands where `--config` is expected; expected `--config <file>` after run",
        ),
        (
            &["run", "--config", "/c", "--verbose", "--config"],
            "`--verbose` stands behind `--config <file>`, where the line ends; expected `--config <file>` \
             after run",
        ),
    ];
    for (line, refusal) in rows {
        let words: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        assert_eq!(parse(&words), Err(refusal.to_owned()), "{line:?}");
    }
}
