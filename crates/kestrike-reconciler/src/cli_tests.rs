use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;

use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};
use crate::attempt::Ruling;
use crate::replace::{Begin, Order};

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

/// The unit is of `Type=exec`: the service manager then reads it active only behind the main process's `execve`
/// of the program (`systemd.service(5)`), which the word `running-file` rests on for the file it names. The
/// type stands in the `[Service]` section, once. Two other texts are refused: the unit's lines with `Type=exec`
/// moved under `[Install]`, which leave the service with the manager's default type, and the unit's lines with
/// `Type=simple` behind `Type=exec`, which state two types. A reading that matched `Type=exec` anywhere in the
/// file would pass both, and one that took a section's first value would pass the second.
#[test]
fn the_unit_s_service_section_states_the_type_exec_once() {
    assert_eq!(setting(UNIT, "Type"), Ok("exec"));
    let (line, section) = ("\nType=exec\n", "[Install]\n");
    for text in [line, section] {
        assert_eq!(UNIT.matches(text).count(), 1, "{text:?}");
    }
    let moved = (UNIT.replace(line, "\n")).replace(section, "[Install]\nType=exec\n");
    assert_eq!(
        setting(&moved, "Type"),
        Err("the unit's [Service] section holds no Type".to_owned())
    );
    let twice = UNIT.replace(line, "\nType=exec\nType=simple\n");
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

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

/// The words of a `replace` that names `kind` and then `flags`, a flag and its value in one text each.
fn replaced(kind: &str, flags: &[&str]) -> Option<Order> {
    let words = flags.iter().flat_map(|flag| flag.splitn(2, ' '));
    let args = ["replace", kind].into_iter().chain(words);
    match parse(&args.map(str::to_owned).collect::<Vec<_>>()) {
        Ok(Command::Replace(order)) => Some(order),
        Ok(other) => panic!("{other:?}"),
        Err(refused) => {
            let expected = "expected `upgrade`, `way-back` or `resume` after replace";
            assert!(refused.starts_with(expected), "{refused}");
            None
        }
    }
}

/// `replace` takes its flags in any order and gives each to the order under its own name. `--differs` stands any
/// number of times on the way back.
#[test]
fn replace_gives_each_flag_to_the_order_in_any_order() {
    let (sha256, outgoing) = (format!("--sha256 {A}"), format!("--outgoing {B}"));
    let (ruled_out, no_hold) = (format!("--ruled-out {B}"), format!("--no-hold-stands {C}"));
    let mut flags = vec![
        "--attempt /kept/a1",
        "--lock /kept/holds",
        "--build /new/build",
        &sha256,
        "--unit /new/unit",
        &outgoing,
        &ruled_out,
        "--by entry 7 of zone 1",
        &no_hold,
    ];
    let begin = Begin {
        build: PathBuf::from("/new/build"),
        sha256: A.to_owned(),
        unit: PathBuf::from("/new/unit"),
        outgoing: B.to_owned(),
        former: None,
        differs: BTreeSet::new(),
        tries: false,
    };
    let ruling = Ruling {
        sha256: B.to_owned(),
        by: "entry 7 of zone 1".to_owned(),
    };
    let mut expected = Order {
        attempt: PathBuf::from("/kept/a1"),
        lock: PathBuf::from("/kept/holds"),
        ruled_out: Some(ruling),
        no_hold: Some(C.to_owned()),
        begin: Some(begin),
    };
    assert_eq!(replaced("upgrade", &flags), Some(expected.clone()));
    flags.reverse();
    assert_eq!(replaced("upgrade", &flags), Some(expected.clone()));
    flags.extend([
        "--differs tick_us",
        "--former /kept/config",
        "--differs population_cap",
        "--until verdict",
    ]);
    let begin = expected.begin.as_mut().unwrap();
    begin.former = Some(PathBuf::from("/kept/config"));
    begin.tries = true;
    begin.differs = ["population_cap", "tick_us"].map(str::to_owned).into();
    assert_eq!(replaced("way-back", &flags), Some(expected.clone()));
    (expected.begin, expected.ruled_out, expected.no_hold) = (None, None, None);
    let resume = [
        "--attempt /kept/a1",
        "--lock /kept/holds",
        "--ruled-out none",
    ];
    assert_eq!(replaced("resume", &resume), Some(expected));
}

/// Each call of `replace` that the operator's guide prints is a command line that the program takes, once each
/// placeholder holds a value of its kind: a digest, `none` where the placeholder names it, or a path. The three calls
/// are an upgrade, a `resume` and a way back with the former build's configuration.
#[test]
fn each_call_of_replace_in_the_guide_is_a_line_that_the_program_takes() {
    let guide = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/agents/reconciler.md"
    );
    let guide = std::fs::read_to_string(guide).unwrap();
    let calls =
        (guide.split("```")).filter_map(|block| block.strip_prefix("sh\n<the new file> replace "));
    let mut begun = Vec::new();
    for call in calls {
        let mut line = String::new();
        for (at, part) in call.replace("\\\n", " ").split(['<', '>']).enumerate() {
            line += match at % 2 {
                0 => part,
                _ if part.starts_with("none") => "none",
                _ if part.contains("digest") => A,
                _ => "/p",
            };
        }
        let words = ["replace"].into_iter().chain(line.split_whitespace());
        match parse(&words.map(str::to_owned).collect::<Vec<_>>()) {
            Ok(Command::Replace(order)) => begun.push(order.begin.map(|begin| begin.former)),
            other => panic!("{line}: {other:?}"),
        }
    }
    let former = PathBuf::from("/p/former.config");
    assert_eq!(begun, [Some(None), None, Some(Some(former))]);
}

/// `replace` refuses a line that leaves out a word it needs, the ruling among them, that gives one twice, one of
/// another kind of order, a relative path, a digest of another shape or a ruling with no entry. An attempt that begins
/// rules out none but the outgoing build.
#[test]
fn replace_refuses_a_line_that_leaves_a_word_out_or_rules_the_incoming_build_out() {
    let (sha256, outgoing) = (format!("--sha256 {A}"), format!("--outgoing {B}"));
    let upgrade = [
        "--attempt /kept/a1",
        "--lock /kept/holds",
        "--build /new/build",
        &sha256,
        "--unit /new/unit",
        &outgoing,
        "--ruled-out none",
    ];
    assert!(replaced("upgrade", &upgrade).is_some(), "premise");
    for left_out in 0..upgrade.len() {
        let mut flags = upgrade.to_vec();
        let flag = flags.remove(left_out);
        assert_eq!(replaced("upgrade", &flags), None, "without {flag}");
    }
    let resume = [
        "--attempt /kept/a1",
        "--lock /kept/holds",
        "--ruled-out none",
    ];
    assert!(replaced("resume", &resume).is_some(), "premise");
    assert_eq!(
        replaced("resume", &resume[..2]),
        None,
        "with no word on a ruling"
    );
    assert_eq!(
        replaced("way-back", &upgrade),
        None,
        "with no former configuration"
    );
    assert_eq!(replaced("halt", &resume), None);
    let tries = [&resume[..], &["--until verdict"]].concat();
    assert_eq!(
        replaced("resume", &tries),
        None,
        "a `resume` makes no `verdict`"
    );
    for more in [
        "--lock /kept/holds",
        "--former /kept/config",
        "--differs tick_us",
        "--by entry 7",
        "--kept /kept/b",
        "--until start",
        "--lock",
    ] {
        assert_eq!(
            replaced("upgrade", &[&upgrade[..], &[more]].concat()),
            None,
            "{more}"
        );
    }
    assert_eq!(
        replaced("resume", &[&resume[..], &["--build /new/build"]].concat()),
        None
    );
    let ruled_out = format!("--ruled-out {A}");
    for (at, flags) in [
        (0, &["--attempt a1"][..]),
        (1, &["--lock holds"]),
        (3, &["--sha256 AAAA"]),
        (6, &["--ruled-out entry-7"]),
        (6, &[&ruled_out, "--by entry 7"]),
        (6, &[&ruled_out]),
    ] {
        let (ahead, behind) = (&upgrade[..at], &upgrade[at + 1..]);
        assert_eq!(
            replaced("upgrade", &[ahead, flags, behind].concat()),
            None,
            "{flags:?}"
        );
    }
}
