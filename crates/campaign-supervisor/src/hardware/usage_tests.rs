use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

use super::super::cli::{DISPOSE_OPTIONS, REPEATED_OPTION, RUN_OPTIONS, exit};
use super::super::target::{
    DEFAULT_CARGO, DEFAULT_CUSTODY, DEFAULT_FIS_MANIFEST, DEFAULT_LAUNCHER, DEFAULT_MANIFEST,
};
use super::{asked, text};
use crate::exit::Exit;
use crate::record::HardwareClass;

fn admitted() -> BTreeSet<&'static str> {
    RUN_OPTIONS
        .iter()
        .chain(DISPOSE_OPTIONS)
        .copied()
        .chain([REPEATED_OPTION])
        .collect()
}

fn code(class: HardwareClass) -> u8 {
    Exit::Supervisor(exit(Some(class))).code()
}

fn words(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn readme_section() -> &'static str {
    let readme = include_str!("../../README.md");
    let (_, section) = readme
        .split_once("\n## Hardware runs\n")
        .expect("the README holds the section on hardware runs");
    section
        .split_once("\n## ")
        .map_or(section, |(section, _)| section)
}

/// Each new `HardwareClass::ALL` name requires an explicit expected exit
/// code.
#[test]
fn a_completed_run_alone_exits_0_and_a_held_run_alone_exits_4() {
    let expected = BTreeMap::from([
        ("completed", 0),
        ("held", 4),
        ("gated", 1),
        ("unrun", 1),
        ("uncredited", 1),
        ("interrupted", 1),
        ("rejected", 1),
        ("infrastructure", 1),
    ]);
    let codes: BTreeMap<&str, u8> = HardwareClass::ALL
        .iter()
        .map(|class| (class.name(), code(*class)))
        .collect();
    assert_eq!(codes, expected);
    assert_eq!(Exit::Supervisor(exit(None)).code(), 1);
}

#[test]
fn the_usage_names_the_options_the_reader_admits_and_no_other() {
    let usage = text();
    let named: BTreeSet<&str> = usage
        .split(|byte: char| !(byte.is_ascii_lowercase() || byte == '-'))
        .filter(|word| word.starts_with("--"))
        .collect();
    assert_eq!(named, admitted());
}

#[test]
fn the_usage_gives_each_class_with_the_exit_of_a_run_that_prints_it() {
    let usage = text();
    let (_, list) = usage
        .split_once("exits by the record's class: ")
        .expect("the usage opens its list of classes");
    let (list, _) = list.split_once(".\n").expect("the list ends its line");
    let mut named = BTreeSet::new();
    for clause in list.split("; ") {
        let name = clause.split(',').next().expect("a clause names its class");
        let class = HardwareClass::ALL
            .iter()
            .find(|class| class.name() == name)
            .unwrap_or_else(|| panic!("the usage names the unknown class `{name}`"));
        assert!(named.insert(name), "the usage names `{name}` twice");
        if *class != HardwareClass::Unrun {
            let stated = format!("exit {}", code(*class));
            assert!(clause.ends_with(&stated), "`{clause}` lacks `{stated}`");
        }
    }
    assert_eq!(named.len(), HardwareClass::ALL.len());
}

#[test]
fn the_usage_states_the_default_of_each_option_that_has_one() {
    let usage = text();
    for stated in [
        "--manifest scripts/hardware-profiles.json;",
        "--fis-manifest scripts/fis-profiles.json;",
        "--lane and --fis scripts/tool.sh;",
        "--custody /var/tmp/kestrike-hardware-custody;",
        "--cargo cargo;",
        "--grace 900 for an episode.",
    ] {
        assert!(usage.contains(stated), "the usage lacks `{stated}`");
    }
}

#[test]
fn a_help_word_asks_for_the_usage_only_as_the_last_of_one_or_two_words() {
    for list in [&["--help"][..], &["run", "--help"], &["dispose", "--help"]] {
        assert!(asked(&words(list)), "{list:?} asks for the usage");
    }
    for list in [
        &[][..],
        &["run"],
        &["help"],
        &["-h"],
        &["start", "--help"],
        &["--help", "run"],
        &["run", "--state", "--help"],
        &["run", "--help", "--state"],
    ] {
        assert!(!asked(&words(list)), "{list:?} goes to the command");
    }
}

#[test]
fn the_readme_section_names_each_option_and_each_default() {
    let section = readme_section();
    let defaults = [
        DEFAULT_MANIFEST,
        DEFAULT_FIS_MANIFEST,
        DEFAULT_LAUNCHER,
        DEFAULT_CUSTODY,
        DEFAULT_CARGO,
    ];
    for name in admitted().into_iter().chain(defaults) {
        assert!(
            section.contains(&format!("`{name}`")),
            "the section lacks `{name}`"
        );
    }
}

#[test]
fn the_readme_table_gives_each_class_of_the_list_its_exit() {
    let (_, table) = readme_section()
        .split_once("| Class | The run | Exit of `run` |\n| --- | --- | --- |\n")
        .expect("the section holds the class table");
    let rows: BTreeMap<&str, &str> = table
        .lines()
        .take_while(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split(" | ").collect();
            assert_eq!(cells.len(), 3, "{line}");
            (cells[0].trim().trim_matches('`'), cells[2].trim())
        })
        .collect();
    let classes: BTreeSet<&str> = HardwareClass::ALL
        .iter()
        .map(|class| class.name())
        .collect();
    assert_eq!(rows.keys().copied().collect::<BTreeSet<_>>(), classes);
    for class in HardwareClass::ALL {
        let cell = rows[class.name()];
        let stated = cell.split([';', ' ']).next().unwrap_or(cell);
        assert_eq!(stated, code(*class).to_string(), "{}: {cell}", class.name());
    }
}
