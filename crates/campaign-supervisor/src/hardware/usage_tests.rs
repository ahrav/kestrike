use std::collections::BTreeSet;
use std::ffi::OsString;

use super::super::cli::{DISPOSE_OPTIONS, REPEATED_OPTION, RUN_OPTIONS};
use super::super::target::{
    DEFAULT_CARGO, DEFAULT_CUSTODY, DEFAULT_FIS_MANIFEST, DEFAULT_LAUNCHER, DEFAULT_MANIFEST,
};
use super::{asked, text};
use crate::record::HardwareClass;

fn admitted() -> BTreeSet<&'static str> {
    RUN_OPTIONS
        .iter()
        .chain(DISPOSE_OPTIONS)
        .copied()
        .chain([REPEATED_OPTION])
        .collect()
}

fn classes() -> BTreeSet<&'static str> {
    HardwareClass::ALL
        .iter()
        .map(|class| class.name())
        .collect()
}

fn words(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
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
fn the_usage_lists_the_classes_a_record_takes_and_no_other() {
    let usage = text();
    let (_, list) = usage
        .split_once("The record's class is one of: ")
        .expect("the usage opens its list of classes");
    let (list, _) = list
        .split_once(". A run is held")
        .expect("the usage closes its list of classes");
    let named: BTreeSet<&str> = list
        .split("; ")
        .map(|clause| clause.split([',', ' ']).next().unwrap_or(clause))
        .collect();
    assert_eq!(named, classes());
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
fn the_readme_section_names_each_option_each_class_and_each_default() {
    let readme = include_str!("../../README.md");
    let (_, section) = readme
        .split_once("\n## Hardware runs\n")
        .expect("the README holds the section on hardware runs");
    let section = section
        .split_once("\n## ")
        .map_or(section, |(section, _)| section);
    let defaults = [
        DEFAULT_MANIFEST,
        DEFAULT_FIS_MANIFEST,
        DEFAULT_LAUNCHER,
        DEFAULT_CUSTODY,
        DEFAULT_CARGO,
    ];
    for name in admitted().into_iter().chain(classes()).chain(defaults) {
        assert!(
            section.contains(&format!("`{name}`")),
            "the section lacks `{name}`"
        );
    }
}
