use std::path::PathBuf;

use serde_json::Value;

use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};

const UNIT: &str = include_str!("../kestrike-reconciler.service");
const CATALOG: &str = include_str!("../../kestrike/src/failover/report/alarms.json");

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
fn the_unit_restarts_every_exit_but_the_three_that_wait_for_an_operator() {
    assert_eq!(setting(UNIT, "Restart"), Ok("always"));
    let kept: Vec<Result<u8, _>> = setting(UNIT, "RestartPreventExitStatus")
        .unwrap()
        .split_whitespace()
        .map(str::parse::<u8>)
        .collect();
    assert_eq!(kept, [Ok(EXIT_CONFIG), Ok(EXIT_WITHDRAWN), Ok(EXIT_STATE)]);
}

fn parsed(words: &[&str]) -> Result<Command, String> {
    let words: Vec<String> = words.iter().copied().map(str::to_owned).collect();
    parse(&words)
}

/// Each refused command line reads the sentence of its own slip, which names the word the line was refused at. A
/// parser that answers every refused shape of a command with one sentence, the expected shape, fails each row
/// but the unknown command's. The last four rows leave a file out ahead of an option: the option is read as
/// the file, the refusal falls on a later word, and the sentence says how the option was read.
#[test]
fn a_refused_command_line_names_the_word_it_was_refused_at() {
    let refused: [(&[&str], &str); 18] = [
        (
            &[],
            "no command is given: the commands are init, run, verdict and check",
        ),
        (&["--config", "/c", "init"], "unknown command \"--config\""),
        (
            &["init"],
            "init takes `--config <file>`, and the command line ends ahead of it",
        ),
        (
            &["run", "--config"],
            "`--config` takes a file, and no word follows it",
        ),
        (
            &["init", "--config=/c"],
            "\"--config=/c\" stands where init takes `--config`",
        ),
        (
            &["verdict", "--bogus", "/c"],
            "\"--bogus\" stands where verdict takes `--config`",
        ),
        (
            &["init", "--config", "/c", "--config", "/d"],
            "\"--config\" stands behind the last word init takes",
        ),
        (
            &["run", "--config", "/c", "now"],
            "\"now\" stands behind the last word run takes",
        ),
        (
            &["check", "--config", "/c"],
            "check takes `--candidate <file>`, and the command line ends ahead of it",
        ),
        (
            &["check", "--candidate", "/d", "--config", "/c"],
            "\"--candidate\" stands where check takes `--config`",
        ),
        (
            &[
                "check",
                "--config",
                "/c",
                "--prior",
                "/k",
                "--candidate",
                "/d",
            ],
            "\"--prior\" stands where check takes `--candidate`",
        ),
        (
            &["check", "--config", "/c", "--candidate", "/d", "--prior"],
            "`--prior` takes a file, and no word follows it",
        ),
        (
            &["check", "--config", "/c", "--candidate", "/d", "/k"],
            "\"/k\" stands where check takes `--prior`",
        ),
        (
            &[
                "check",
                "--config",
                "/c",
                "--candidate",
                "/d",
                "--prior",
                "/k",
                "/e",
            ],
            "\"/e\" stands behind the last word check takes",
        ),
        (
            &["check", "--config", "--candidate", "/d"],
            "\"/d\" stands where check takes `--candidate`; \"--candidate\" was read as the file of `--config`",
        ),
        (
            &["check", "--config", "/c", "--candidate", "--prior", "/k"],
            "\"/k\" stands where check takes `--prior`; \"--prior\" was read as the file of `--candidate`",
        ),
        (
            &["init", "--config", "--config", "/c"],
            "\"/c\" stands behind the last word init takes; \"--config\" was read as the file of `--config`",
        ),
        (
            &["check", "--config", "--candidate", "--candidate"],
            "`--candidate` takes a file, and no word follows it; \"--candidate\" was read as the file of `--config`",
        ),
    ];
    for (words, sentence) in refused {
        assert_eq!(parsed(words), Err(sentence.to_owned()), "{words:?}");
    }
}
