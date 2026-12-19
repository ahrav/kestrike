use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::{CAMPAIGN_OPTIONS, EPISODE_OPTIONS, HELP_ROW, SHARED_OPTIONS, WORDS, read};
use crate::args::{Kind, Parsed};
use crate::fis_controller::{Command, OPERATOR_KEYS, check_operator};

#[test]
fn each_word_s_help_names_the_options_its_table_takes() {
    for (word, _, table, usage, options) in WORDS {
        let help = format!("{SHARED_OPTIONS}{options}");
        let rows: Vec<&str> = help
            .lines()
            .filter(|line| line.starts_with("  -"))
            .map(|line| {
                let name = line.trim_start().split(' ').next();
                name.expect("a row names an option").trim_end_matches(',')
            })
            .collect();
        let first: Vec<&str> = table.iter().map(|row| row.names[0]).collect();
        assert_eq!(rows, first, "{word}: the help's rows in the table's order");
        for row in table {
            let shown = match row.kind {
                Kind::Help => {
                    assert_eq!(row.names, HELP_ROW.names);
                    assert!(help.contains("  -h, --help  "), "{word}");
                    "[-h]".to_owned()
                }
                Kind::Value { required, .. } => {
                    let [name] = row.names else {
                        panic!("{word}: a value option has one name: {:?}", row.names);
                    };
                    let label = name
                        .trim_start_matches('-')
                        .replace('-', "_")
                        .to_uppercase();
                    let head = format!("  {name} {label}");
                    let spaced = format!("{head}  ");
                    assert!(
                        help.lines()
                            .any(|line| line == head || line.starts_with(&spaced)),
                        "{word}: {name}"
                    );
                    if required {
                        format!(" {name} {label}")
                    } else {
                        format!(" [{name} {label}]")
                    }
                }
                other => panic!("{word}: an option of another kind: {other:?}"),
            };
            assert!(usage.contains(&shown), "{word}: the usage holds {shown}");
        }
    }
}

fn row(help: &str, option: &str) -> String {
    let head = format!("  {option} ");
    let mut lines = help.lines().skip_while(|line| !line.starts_with(&head));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("the help holds a row for {option}"));
    let rest = lines.take_while(|line| !line.starts_with("  -"));
    std::iter::once(first)
        .chain(rest)
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

fn admitted(words: &[&str], environ: &[(&str, &str)]) -> Command {
    let args: Vec<OsString> = words.iter().map(OsString::from).collect();
    let environ = environ
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    match read(Path::new("/top"), &environ, &args) {
        Parsed::Run(command) => command,
        other => panic!("{words:?} is read, not {other:?}"),
    }
}

fn shown(path: &OsString) -> String {
    path.to_str().expect("a default is UTF-8").to_owned()
}

#[test]
fn each_word_s_help_states_the_default_the_reader_gives_each_option() {
    let episode = admitted(&["episode", "--operator", "o.json", "--profile", "p"], &[]);
    let under_top = |path: &OsString| shown(path).replacen("/top/", "", 1);
    let shared = [
        ("--manifest", under_top(&episode.manifest)),
        ("--artifacts", shown(&episode.artifacts)),
        ("--observer", shown(&episode.observer)),
        ("--aws", episode.aws.to_string()),
        ("--lane", episode.lane.to_string().replacen("/top/", "", 1)),
        ("--hardware-manifest", under_top(&episode.hardware_manifest)),
        ("--poll", episode.poll.to_string()),
        ("--custody", shown(&episode.custody)),
        (
            "--kill-grace-seconds",
            episode.kill_grace_seconds.to_string(),
        ),
        ("--aws-seconds", episode.aws_seconds.to_string()),
    ];
    for (option, default) in &shared {
        let text = row(SHARED_OPTIONS, option);
        assert!(
            text.contains(&format!("(default: {default})"))
                || text.contains(&format!("(default: the checkout's {default})"))
                || text.contains(&format!("(default: {default} of the checkout)")),
            "{option}: {text} states the default {default}"
        );
    }
    let campaign = admitted(&["campaign", "--operator", "o.json"], &[]);
    let budget = row(CAMPAIGN_OPTIONS, "--budget-seconds");
    let default = campaign.budget_seconds.to_string();
    assert!(
        budget.contains(&format!("(default: {default})")),
        "{budget}"
    );
    let named = admitted(
        &["campaign", "--operator", "o.json"],
        &[("KESTRIKE_FIS_PROFILES", "fis-pause fis-family-stop")],
    );
    assert_eq!(named.profiles.to_string(), "fis-pause fis-family-stop");
    let profiles = row(CAMPAIGN_OPTIONS, "--profiles");
    assert!(
        profiles.contains("(default: the value of KESTRIKE_FIS_PROFILES)"),
        "{profiles}"
    );
    assert!(!row(EPISODE_OPTIONS, "--profile").contains("default"));
}

#[test]
fn the_help_and_the_guide_name_each_key_of_the_operator_contract() {
    let operator = row(SHARED_OPTIONS, "--operator");
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/agents/ci.md");
    let guide = fs::read_to_string(&guide).expect("the guide reads");
    let (_, section) = guide
        .split_once("\n### An FIS host\n")
        .expect("the guide holds the section");
    let section = section.split("\n##").next().expect("the section has text");
    let rows: Vec<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split_once('`').map(|(key, _)| key))
        .collect();
    assert_eq!(rows, OPERATOR_KEYS, "the keys of the section's table");
    for key in OPERATOR_KEYS {
        assert!(
            operator
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word == key),
            "the row of --operator names {key}: {operator}"
        );
    }
    let example = section
        .split_once("```json\n")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(example, _)| example)
        .expect("the section holds a contract to copy");
    let example = crate::json::parse(example).expect("the contract is JSON");
    check_operator(&example).expect("the checks admit the section's contract");
}
