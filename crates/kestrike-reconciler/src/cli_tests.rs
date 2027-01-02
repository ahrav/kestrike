use std::path::PathBuf;

use serde_json::Value;

use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};

const UNIT: &str = include_str!("../kestrike-reconciler.service");
const CATALOG: &str = include_str!("../../kestrike/src/failover/report/alarms.json");
const CPU_CHECK: &str = include_str!("../../spdk-sys/native/cpu.c");

/// The lines of `unit` as the service manager reads them (`systemd.syntax(7)`): a line that ends in a backslash
/// is joined to the line behind it, with a blank in the backslash's place, and a comment line, one that opens
/// with `#` or `;`, is left out, inside such a run as outside one.
fn joined(unit: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut open = false;
    for line in unit.lines() {
        if line.starts_with(['#', ';']) {
            continue;
        }
        let (text, continues) = match line.strip_suffix('\\') {
            Some(head) => (format!("{head} "), true),
            None => (line.to_owned(), false),
        };
        match lines.last_mut() {
            Some(last) if open => last.push_str(&text),
            _ => lines.push(text),
        }
        open = continues;
    }
    lines
}

/// The value of the one setting `name` in the `[Service]` section of `unit`, over the lines that [`joined`]
/// gives: a setting that the syntax joins to the value of the line ahead of it is no setting of its own.
pub(crate) fn setting(unit: &str, name: &str) -> Result<String, String> {
    let mut service = false;
    let lines = joined(unit);
    let mut values = lines
        .iter()
        .filter(|line| {
            if line.starts_with('[') {
                service = line.as_str() == "[Service]";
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
        None => Ok(value.to_owned()),
        Some(_) => Err(format!("the unit holds {name} twice")),
    }
}

/// How many lines of `unit` are `line`, whole: a header or a setting that stands as a part of another line, as
/// at the end of a comment, counts for none.
fn standing(unit: &str, line: &str) -> usize {
    unit.lines().filter(|text| *text == line).count()
}

/// `unit` with each line that is `setting` taken out and one put directly behind each line that is `header`.
fn moved(unit: &str, setting: &str, header: &str) -> String {
    let mut text = String::new();
    for line in unit.lines().filter(|line| *line != setting) {
        text.push_str(line);
        text.push('\n');
        if line == header {
            text.push_str(setting);
            text.push('\n');
        }
    }
    text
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
    let streams = |unit: &str| ["StandardOutput", "StandardError"].map(|name| setting(unit, name));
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
    assert_eq!(setting(UNIT, "Restart"), Ok("always".to_owned()));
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

/// The limit stands in the `[Service]` section, once, and the text with the line moved under another header
/// states none. A header and the line are counted as whole lines: the second text holds a comment that ends in
/// `[Install]`, which a count of the header as a part of a line reads as a second section, and a move behind
/// that part would leave the line in the `[Service]` section.
#[test]
fn the_unit_bounds_a_core_at_one_byte() {
    let line = "LimitCORE=1";
    let noted = UNIT.replace(
        "\nLimitCORE=1\n",
        "\n# No limit stands under [Install]\nLimitCORE=1\n",
    );
    assert_ne!(noted, UNIT, "premise: the comment stands in the text");
    for unit in [UNIT, noted.as_str()] {
        assert_eq!(setting(unit, "LimitCORE"), Ok("1".to_owned()));
        assert_eq!(standing(unit, line), 1);
        for header in ["[Unit]", "[Install]"] {
            assert_eq!(standing(unit, header), 1, "{header}");
            assert_eq!(
                setting(&moved(unit, line, header), "LimitCORE"),
                Err("the unit's [Service] section holds no LimitCORE".to_owned()),
                "{header}"
            );
        }
    }
}

/// The unit is of `Type=exec`: the service manager then reads it active only behind the main process's `execve`
/// of the program (`systemd.service(5)`), which the word `running-file` rests on for the file it names. The
/// type stands in the `[Service]` section, once. Three other texts are refused: the unit's lines with `Type=exec`
/// moved under `[Install]`, which leave the service with the manager's default type, the unit's lines with
/// `Type=simple` behind `Type=exec`, which state two types, and the unit's lines with `Type=exec` behind a line
/// that ends in a backslash, with comment lines between the two or none, which the syntax joins to that line's
/// value (`systemd.syntax(7)`). A reading that matched `Type=exec` anywhere in the file would pass all three, one
/// that took a section's first value would pass the second, and one that read each line of the file as a
/// setting of its own would pass the third. The header and the line are counted as whole lines, over the unit
/// and over its text with a comment that ends in `[Install]`.
#[test]
fn the_unit_s_service_section_states_the_type_exec_once() {
    let (line, header) = ("Type=exec", "[Install]");
    let noted = UNIT.replace(
        "\nType=exec\n",
        "\n# No type stands under [Install]\nType=exec\n",
    );
    assert_ne!(noted, UNIT, "premise: the comment stands in the text");
    for unit in [UNIT, noted.as_str()] {
        assert_eq!(setting(unit, "Type"), Ok("exec".to_owned()));
        for text in [line, header] {
            assert_eq!(standing(unit, text), 1, "{text:?}");
        }
        assert_eq!(
            setting(&moved(unit, line, header), "Type"),
            Err("the unit's [Service] section holds no Type".to_owned())
        );
    }
    for joined in [
        "\nEnvironment=A=1 \\\nType=exec\n",
        "\nEnvironment=A=1 \\\n# a comment\n; and another\nType=exec\n",
    ] {
        let continued = UNIT.replace("\nType=exec\n", joined);
        assert_eq!(
            setting(&continued, "Type"),
            Err("the unit's [Service] section holds no Type".to_owned()),
            "{joined:?}"
        );
    }
    let twice = UNIT.replace("\nType=exec\n", "\nType=exec\nType=simple\n");
    assert_eq!(
        setting(&twice, "Type"),
        Err("the unit holds Type twice".to_owned())
    );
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

/// `running-file` takes `--kept <file>` any number of times and keeps the paths in the command line's order:
/// no path, one path, and three paths named against their sorted order, which a parse that sorted them would
/// list otherwise.
#[test]
fn running_file_keeps_each_kept_path_in_the_command_line_s_order() {
    let parsed = |words: &[&str]| {
        let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        parse(&args)
    };
    let command = |paths: &[&str]| {
        let kept = paths.iter().map(PathBuf::from).collect();
        Ok(Command::RunningFile { kept })
    };
    assert_eq!(parsed(&["running-file"]), command(&[]));
    let one = ["running-file", "--kept", "/kept/one"];
    assert_eq!(parsed(&one), command(&["/kept/one"]));
    let three = [
        "running-file",
        "--kept",
        "/kept/c",
        "--kept",
        "/kept/a",
        "--kept",
        "/kept/b",
    ];
    assert_eq!(parsed(&three), command(&["/kept/c", "/kept/a", "/kept/b"]));
}
