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
        (vec!["run", "--config", forged], 3),
        (
            vec!["init", "--config", "/etc/kestrike\u{1b}[2K/config.json"],
            3,
        ),
        (
            vec!["check", "--config", "/etc/c.json", "--candidate", forged],
            5,
        ),
        (
            vec![
                "check",
                "--config",
                "/etc/c.json",
                "--candidate",
                "/etc/d.json",
                "--prior",
                forged,
            ],
            7,
        ),
        (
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
            9,
        ),
    ];
    for (line, place) in lines {
        let args: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        let refused = parse(&args).expect_err("the command line is refused");
        let expected = format!("expected no control character, and word {place} holds one");
        assert_eq!(refused, expected, "{line:?}");
    }
}

/// The words of `line`, split at its spaces, with the word `DIGEST` standing for 64 lowercase hexadecimal digits
/// and `UPPER` for the same digits in uppercase.
fn spoken(line: &str) -> Vec<String> {
    let digest = "ab".repeat(32);
    let word = |word: &str| match word {
        "DIGEST" => digest.clone(),
        "UPPER" => digest.to_uppercase(),
        word => word.to_owned(),
    };
    line.split(' ')
        .filter(|word| !word.is_empty())
        .map(word)
        .collect()
}

/// Each refusal names the first word that departs from the command's form by its count on the command line,
/// where word 1 is the command, and the word or the kind of value the form has at that place. The expected
/// lines are written by hand from the usage. A parser that counted from the first word behind the command, one
/// that named the last departing word in the first one's place, and one that answered each of these lines with
/// one text for its command would each fail a row. `H` in a row stands for `--config /c --candidate /n`.
#[test]
fn a_refused_command_line_names_the_first_word_that_departs_from_the_form_by_its_place() {
    let rows = [
        (
            "",
            "expected a command as word 1, where the command line ends",
        ),
        (
            "run",
            "expected `--config` as word 2, where the command line ends",
        ),
        ("run --confg /c", "expected `--config` as word 2"),
        ("run --config=/c", "expected `--config` as word 2"),
        ("run -c /c", "expected `--config` as word 2"),
        (
            "init --candidate /n",
            "expected `--config` as word 2, where `--candidate` stands",
        ),
        (
            "verdict --config",
            "expected a file as word 3, the value of `--config`, where the command line ends",
        ),
        ("run --config /c extra", "expected no word 4"),
        (
            "run --config /c --candidate /n",
            "expected no word 4, where `--candidate` stands",
        ),
        (
            "marks",
            "expected a file as word 2, where the command line ends",
        ),
        ("marks /a /b", "expected no word 3"),
        (
            "check --candidate /n --config /c",
            "expected `--config` as word 2, where `--candidate` stands",
        ),
        (
            "check --config /c --directory /n",
            "expected `--candidate` as word 4, where `--directory` stands",
        ),
        (
            "check H --prior",
            "expected a file as word 7, the value of `--prior`, where the command line ends",
        ),
        (
            "check H --prior /k",
            "expected `--prior-sha256 <digest>` beside `--prior`",
        ),
        (
            "check H --prior-sha256 DIGEST",
            "expected `--prior <file>` beside `--prior-sha256`",
        ),
        (
            "check H --prior /k --prior-sha256 UPPER",
            "expected 64 lowercase hexadecimal digits as word 9, the value of `--prior-sha256`",
        ),
        (
            "check H --prior /k --prior-sha256 DIGEST --prior /k",
            "expected `--prior` once, and word 10 gives it again",
        ),
        (
            "check H --uncompared --prior /k --prior-sha256 DIGEST",
            "expected no `--prior` beside `--uncompared`",
        ),
        (
            "check H --retire",
            "expected a host's number above zero in decimal digits as word 7, the value of \
             `--retire`, where the command line ends",
        ),
        (
            "check H --retire 0",
            "expected a host's number above zero in decimal digits as word 7, the value of \
             `--retire`",
        ),
        (
            "check H --retire 13 --retire host-7",
            "expected a host's number above zero in decimal digits as word 9, the value of \
             `--retire`",
        ),
        (
            "check H --retire 13 --retire 13",
            "expected each host of `--retire` once, and word 9 gives one again",
        ),
        (
            "check H --uncompared --uncompared",
            "expected `--uncompared` once, and word 7 gives it again",
        ),
        (
            "check H --retire 13 --sha256 DIGEST",
            "expected `--prior`, `--prior-sha256`, `--retire` or `--uncompared` as word 8, where \
             `--sha256` stands",
        ),
        (
            "check H /k",
            "expected `--prior`, `--prior-sha256`, `--retire` or `--uncompared` as word 6",
        ),
        (
            "install H --lock /l --directory /d --sha256 DIGEST",
            "expected `--sha256` as word 6, where `--lock` stands",
        ),
        (
            "install H --sha256 UPPER --lock /l --directory /d",
            "expected 64 lowercase hexadecimal digits as word 7, the value of `--sha256`",
        ),
        (
            "install H --sha256 --lock /l --directory /d",
            "expected 64 lowercase hexadecimal digits as word 7, the value of `--sha256`, where \
             `--lock` stands",
        ),
        (
            "install H --sha256 DIGEST --directory /d",
            "expected `--lock` as word 8, where `--directory` stands",
        ),
        (
            "install H --sha256 DIGEST --lock /l --directory",
            "expected a file as word 11, the value of `--directory`, where the command line ends",
        ),
    ];
    for (line, expected) in rows {
        let args = spoken(&line.replace(" H", " --config /c --candidate /n"));
        assert_eq!(parse(&args), Err(expected.to_owned()), "{line}");
    }
}

/// A refusal opens with one of the two openings that the runbooks count in a refused run's standard error, and
/// one that opens `expected ` copies a word of the command line only where the word is a flag: a path, a digest
/// and a flag given by mistake stand in no such line. Each word here that is no flag holds `Q`, which no line
/// of the program holds, and the one `unknown command` line quotes its first word.
#[test]
fn a_refusal_opens_expected_or_unknown_command_and_copies_no_word_that_is_no_flag() {
    let lines = [
        "Qrun --config /Qc",
        "run --Qconfig /Qc",
        "run --config /Qc Qextra",
        "marks /Qa /Qb",
        "--help Qinit",
        "format-set /Qc",
        "check --config /Qc --candidate /Qn --retire Q7",
        "check --config /Qc --candidate /Qn --prior /Qk --prior-sha256 Qdigest",
        "install --config /Qc --candidate /Qn --sha256 Qdigest --lock /Ql",
    ];
    for line in lines {
        let refused = parse(&spoken(line)).expect_err("the command line is refused");
        let unknown = refused == "unknown command \"Qrun\"";
        assert!(
            unknown || refused.starts_with("expected "),
            "{line}: {refused}"
        );
        assert!(unknown || !refused.contains('Q'), "{line}: {refused}");
    }
    assert_eq!(
        super::not_text(2),
        "expected valid UTF-8, and word 3 holds another byte"
    );
}
