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

/// Each place is counted by hand over the words behind the command, from 1, and `None` stands for words
/// that end ahead of the form's end.
#[test]
fn a_refused_check_or_install_line_names_the_place_of_the_first_word_that_leaves_its_form() {
    let digest = "ab".repeat(32);
    let (short, upper) = (&digest[..63], digest.to_uppercase());
    let installed = [
        "--config",
        "/c",
        "--candidate",
        "/n",
        "--sha256",
        &digest,
        "--lock",
        "/l",
        "--directory",
        "/d",
    ];
    let checked = &installed[..4];
    let mut capitals = installed;
    capitals[5] = &upper;
    let mut misspelled = installed;
    (misspelled[5], misspelled[6]) = ("abc", "--lokc");
    let mut exchanged = installed;
    exchanged.swap(6, 8);
    let rows: [(&str, Vec<&str>, Option<usize>); 20] = [
        (
            "check",
            vec!["--candidate", "/n", "--config", "/c"],
            Some(1),
        ),
        (
            "check",
            vec!["--config", "/c", "--candidiate", "/n"],
            Some(3),
        ),
        (
            "check",
            vec!["--config", "/c", "--retire", "12", "--candidate", "/n"],
            Some(3),
        ),
        ("check", [checked, &["--retire=12"]].concat(), Some(5)),
        (
            "check",
            [checked, &["--prior", "/k", "--prior-sha256", short]].concat(),
            Some(8),
        ),
        ("check", [checked, &["--prior", "/k"]].concat(), None),
        ("check", vec!["--config", "/c", "--candidate"], None),
        ("check", vec!["--config", "/c"], None),
        ("check", vec![], None),
        (
            "check",
            [checked, &["--retire", "13", "--retire", "13"]].concat(),
            Some(8),
        ),
        (
            "check",
            [
                checked,
                &["--uncompared", "--prior", "/k", "--prior-sha256", &digest],
            ]
            .concat(),
            Some(6),
        ),
        (
            "check",
            [
                checked,
                &["--prior", "/k", "--prior-sha256", &digest, "--uncompared"],
            ]
            .concat(),
            Some(9),
        ),
        ("check", [checked, &["--retire"]].concat(), None),
        ("check", [checked, &["--retire", "0"]].concat(), Some(6)),
        (
            "install",
            [checked, &["--retire", "12"], &installed[4..]].concat(),
            Some(5),
        ),
        ("install", capitals.to_vec(), Some(6)),
        ("install", misspelled.to_vec(), Some(6)),
        ("install", installed[..8].to_vec(), None),
        (
            "install",
            [&installed[..], &["--retire", "12", "--lock", "/l"]].concat(),
            Some(13),
        ),
        ("install", exchanged.to_vec(), Some(7)),
    ];
    for (command, words, place) in rows {
        let line: Vec<String> = [command]
            .iter()
            .chain(&words)
            .map(|word| (*word).to_owned())
            .collect();
        let refused = parse(&line).expect_err("the command line is refused");
        let clause = match place {
            Some(place) => {
                format!("; word {place} behind `{command}` is the first that leaves that form")
            }
            None => format!("; the words behind `{command}` end where that form requires another"),
        };
        let form = refused.strip_suffix(&clause);
        let form = form.unwrap_or_else(|| panic!("{line:?}: {refused}"));
        assert!(form.starts_with("expected `--config <file> --candidate <file>"));
        assert!(form.ends_with(&format!(" after {command}")), "{line:?}");
        for word in [
            "/c",
            "/n",
            "/k",
            "/l",
            "/d",
            "--retire=12",
            "--candidiate",
            "--lokc",
            short,
        ] {
            assert!(!refused.contains(word), "{line:?}: the line quotes {word}");
        }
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
