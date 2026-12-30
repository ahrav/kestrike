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

#[test]
fn an_argument_that_holds_a_control_character_is_refused_and_not_printed() {
    let forged = "/etc/kestrike\ntick=1 zone=1 /config.json";
    let digest = "ab".repeat(32);
    let lines = [
        (vec!["run", "--config", forged], "word 2 behind the command"),
        (
            vec!["init", "--config", "/etc/kestrike\u{1b}[2K/config.json"],
            "word 2 behind the command",
        ),
        (
            vec!["check", "--config", "/etc/c.json", "--candidate", forged],
            "word 4 behind the command",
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
            "word 6 behind the command",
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
            "word 8 behind the command",
        ),
        (vec!["check\r", "--config", "/etc/c.json\r"], "the command"),
    ];
    for (line, place) in lines {
        let args: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        let refused = parse(&args).expect_err("the command line is refused");
        let expected =
            format!("expected no control character in the command line, where {place} holds one");
        assert_eq!(refused, expected, "{line:?}");
    }
}

/// Each line holds one slip, and its place is the slipped word's count behind the command, counted by hand.
/// `slipped` has a key's shape and stands where a slip can put a key: in a flag's place, behind `--retire` and
/// among the optional words. The three first lines hold an optional word ahead of a fixed one, as a
/// retirement's `--retire` behind `--candidate` in `install`, where it stands in `check`.
#[test]
fn a_refused_word_of_check_or_install_is_named_by_its_count_and_not_printed() {
    let digest = "ab".repeat(32);
    let slipped = "c0ffee11".repeat(8);
    let (config, new, lock, directory) = (
        "/etc/c.json",
        "/etc/d.json.new",
        "/etc/d.lock",
        "/etc/d.json",
    );
    let check = ["check", "--config", config, "--candidate", new];
    let install = [
        ["install", "--config", config, "--candidate", new].as_slice(),
        &[
            "--sha256",
            &digest,
            "--lock",
            lock,
            "--directory",
            directory,
        ],
    ]
    .concat();
    let with = |head: &[&'static str], tail: &[&'static str]| [head, tail].concat();
    let put = |at: usize, word| {
        let mut line = install.clone();
        line[at] = word;
        line
    };
    let host = "is no host's number or names a host a second time";
    let none = "is none of `--prior`, `--prior-sha256`, `--retire`, `--lost` and `--uncompared`";
    let pair = "`--prior` and `--prior-sha256` stand one without the other".to_owned();
    let early = |count: usize, optional: &str, fixed: &str| {
        format!(
            "word {count} is `{optional}`, an optional word, and `{fixed}` stands ahead of every optional word"
        )
    };
    let cases: [(Vec<&str>, String); 21] = [
        (
            with(&["check", "--retire", "12"], &check[1..]),
            early(1, "--retire", "--config"),
        ),
        (
            [&install[..5], &["--retire", "12"], &install[5..]].concat(),
            early(5, "--retire", "--sha256"),
        ),
        (
            [&install[..9], &["--uncompared"], &install[9..]].concat(),
            early(9, "--uncompared", "--directory"),
        ),
        (vec!["check"], "`--config`, word 1, is missing".to_owned()),
        (
            check[..2].to_vec(),
            "`--config`, word 1, has no word behind it".to_owned(),
        ),
        (
            check[..3].to_vec(),
            "`--candidate`, word 3, is missing".to_owned(),
        ),
        (
            with(&check[..3], &["--candiate", new]),
            "word 3 is not `--candidate`".to_owned(),
        ),
        (
            with(&["check", "--candidate", new], &check[1..3]),
            "word 1 is not `--config`".to_owned(),
        ),
        ([&check[..], &[&slipped]].concat(), format!("word 5 {none}")),
        (with(&check, &["--retire=12"]), format!("word 5 {none}")),
        (
            [&check[..], &["--retire", &slipped]].concat(),
            format!("word 6, behind `--retire`, {host}"),
        ),
        (
            with(&check, &["--retire", "12", "--retire", "12"]),
            format!("word 8, behind `--retire`, {host}"),
        ),
        (
            with(&check, &["--uncompared", "--uncompared"]),
            "word 6 is a second `--uncompared`".to_owned(),
        ),
        (with(&check, &["--prior", "/k"]), pair),
        (
            [
                &check[..],
                &["--prior", "/k", "--prior-sha256", &digest, "--uncompared"],
            ]
            .concat(),
            "`--prior` stands beside `--uncompared`".to_owned(),
        ),
        (
            put(6, ""),
            "word 6, behind `--sha256`, is not 64 lowercase hexadecimal digits".to_owned(),
        ),
        (
            [
                &install[..5],
                &["--lock", lock, "--sha256", &digest],
                &install[9..],
            ]
            .concat(),
            "word 5 is not `--sha256`".to_owned(),
        ),
        (put(7, &slipped), "word 7 is not `--lock`".to_owned()),
        (
            install[..9].to_vec(),
            "`--directory`, word 9, is missing".to_owned(),
        ),
        (
            install[..10].to_vec(),
            "`--directory`, word 9, has no word behind it".to_owned(),
        ),
        (
            [&install[..], &["--lost", "0"]].concat(),
            format!("word 12, behind `--lost`, {host}"),
        ),
    ];
    for (line, place) in cases {
        let args: Vec<String> = line.iter().map(|word| (*word).to_owned()).collect();
        let refused = parse(&args).expect_err("the command line is refused");
        let end = format!(" after {}, where {place}", line[0]);
        assert!(
            refused.starts_with("expected `--config <file> --candidate <file>"),
            "{line:?}: {refused}"
        );
        assert!(refused.ends_with(&end), "{line:?}: {refused}");
        let typed = [
            config,
            new,
            lock,
            "/k",
            &slipped,
            &digest,
            "--candiate",
            "--retire=12",
        ];
        for word in typed {
            assert!(!refused.contains(word), "{line:?} prints {word}: {refused}");
        }
    }
}
