use std::path::PathBuf;

use serde_json::Value;

use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};

const UNIT: &str = include_str!("../kestrike-reconciler.service");
const CATALOG: &str = include_str!("../../kestrike/src/failover/report/alarms.json");
const CPU_CHECK: &str = include_str!("../../spdk-sys/native/cpu.c");

fn setting<'a>(unit: &'a str, name: &str) -> Result<&'a str, String> {
    let mut service = false;
    let mut values = unit
        .lines()
        .filter(|line| {
            if line.starts_with('[') {
                service = *line == "[Service]";
            }
            service
        })
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| key.trim() == name)
        .map(|(_, value)| value);
    let value = values
        .next()
        .ok_or(format!("the unit's [Service] section holds no {name}"))?;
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
fn the_unit_bounds_a_core_at_one_byte() {
    assert_eq!(setting(UNIT, "LimitCORE"), Ok("1"));
    let line = "\nLimitCORE=1\n";
    assert_eq!(UNIT.matches(line).count(), 1);
    for section in ["[Unit]\n", "[Install]\n"] {
        assert_eq!(UNIT.matches(section).count(), 1, "{section}");
        let moved = (UNIT.replace(line, "\n")).replace(section, &format!("{section}LimitCORE=1\n"));
        assert_eq!(
            setting(&moved, "LimitCORE"),
            Err("the unit's [Service] section holds no LimitCORE".to_owned()),
            "{section}"
        );
    }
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
        lost: Vec::new(),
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
    let lost = [
        "--lost", "7", "--retire", "13", "--retire", "7", "--lost", "13",
    ];
    let both = crate::check::Words {
        lost: vec![host(7), host(13)],
        ..words(None, &[13, 7], false)
    };
    let named = |words| Command::Check {
        config: PathBuf::from("/c"),
        candidate: PathBuf::from("/n"),
        words,
    };
    assert_eq!(parsed(&lost), Ok(named(both)));
    let upper = digest.to_uppercase();
    let refused: [&[&str]; 20] = [
        &["--lost"],
        &["--lost", "0"],
        &["--lost", "+13"],
        &["--lost", "13 "],
        &["--lost", "18446744073709551616"],
        &["--retire", "13", "--lost", "13", "--lost", "13"],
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

/// A refused command line of `check` or `install` reads the line of the first word the parse refuses: the flag
/// by its name and its place, and no word of the command line. A parse that answers every refusal with one
/// sentence fails each row, one that copies the refused word into its line fails each row whose word is no
/// flag, and one that judges the digest ahead of the order of the leading words fails the last row.
#[test]
fn a_refused_check_or_install_names_the_first_word_it_refuses() {
    let digest = "ab".repeat(32);
    let upper = digest.to_uppercase();
    let refused = |command: &str, tail: &[&str]| {
        let words: Vec<String> = [command]
            .iter()
            .chain(tail)
            .map(|word| (*word).to_owned())
            .collect();
        parse(&words).expect_err("the command line is refused")
    };
    let unknown = "expected one of `--prior`, `--prior-sha256`, `--retire`, `--lost` and `--uncompared`, where \
                   another word stands";
    let number = "decimal digits alone, from 1 to 18446744073709551615";
    let retire = format!("expected a host's number behind `--retire`: {number}");
    let lost = format!("expected a host's number behind `--lost`: {number}");
    let head = ["--config", "/c", "--candidate", "/n"];
    let checks: [(&[&str], &str); 17] = [
        (
            &[],
            "expected `--config` as the first word after check, where the command line ends",
        ),
        (
            &["--candidate", "/n", "--config", "/c"],
            "expected `--config` as the first word after check, where another word stands",
        ),
        (
            &["--config"],
            "expected a value behind `--config`, the last word",
        ),
        (
            &["--config", "/c"],
            "expected `--candidate` behind the value of `--config`, where the command line ends",
        ),
        (
            &["--config", "/c", "--directory", "/n"],
            "expected `--candidate` behind the value of `--config`, where another word stands",
        ),
        (&[&head[..], &["--dry-run"]].concat(), unknown),
        (&[&head[..], &["--retire", "13", "/k"]].concat(), unknown),
        (
            &[&head[..], &["--prior"]].concat(),
            "expected a value behind `--prior`, the last word",
        ),
        (
            &[&head[..], &["--prior", "/k"]].concat(),
            "expected `--prior-sha256 <digest>` beside `--prior <file>`",
        ),
        (
            &[&head[..], &["--prior-sha256", &digest]].concat(),
            "expected `--prior <file>` beside `--prior-sha256 <digest>`",
        ),
        (
            &[&head[..], &["--prior", "/k", "--prior-sha256", &upper]].concat(),
            "expected 64 lowercase hexadecimal digits behind `--prior-sha256`",
        ),
        (
            &[
                &head[..],
                &["--prior", "/k", "--prior-sha256", &digest, "--prior", "/k"],
            ]
            .concat(),
            "expected `--prior` at most once",
        ),
        (
            &[
                &head[..],
                &["--prior", "/k", "--prior-sha256", &digest, "--uncompared"],
            ]
            .concat(),
            "expected no `--prior` beside `--uncompared`",
        ),
        (&[&head[..], &["--retire", "host12"]].concat(), &retire),
        (&[&head[..], &["--lost", "0"]].concat(), &lost),
        (
            &[&head[..], &["--retire", "13", "--retire", "13"]].concat(),
            "expected each host behind `--retire` once",
        ),
        (
            &[&head[..], &["--uncompared", "--uncompared"]].concat(),
            "expected `--uncompared` at most once",
        ),
    ];
    for (tail, line) in checks {
        assert_eq!(refused("check", tail), line, "{tail:?}");
    }
    let installs: [(&[&str], &str); 6] = [
        (
            &[&head[..], &["--lock", "/l", "--sha256", &digest]].concat(),
            "expected `--sha256` behind the value of `--candidate`, where another word stands",
        ),
        (
            &[
                &head[..],
                &["--sha256", &upper, "--lock", "/l", "--directory", "/d"],
            ]
            .concat(),
            "expected 64 lowercase hexadecimal digits behind `--sha256`",
        ),
        (
            &[
                &head[..],
                &[
                    "--sha256",
                    &digest[..63],
                    "--lock",
                    "/l",
                    "--directory",
                    "/d",
                ],
            ]
            .concat(),
            "expected 64 lowercase hexadecimal digits behind `--sha256`",
        ),
        (
            &[&head[..], &["--sha256", &digest, "--lock", "/l"]].concat(),
            "expected `--directory` behind the value of `--lock`, where the command line ends",
        ),
        (
            &[
                &head[..],
                &["--sha256", &digest, "--lock", "/l", "--directory"],
            ]
            .concat(),
            "expected a value behind `--directory`, the last word",
        ),
        (
            &[
                &head[..],
                &["--sha256", "abc", "--directory", "/d", "--lock", "/l"],
            ]
            .concat(),
            "expected `--lock` behind the value of `--sha256`, where another word stands",
        ),
    ];
    for (tail, line) in installs {
        assert_eq!(refused("install", tail), line, "{tail:?}");
    }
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
