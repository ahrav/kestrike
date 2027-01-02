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

fn readme_example() -> &'static str {
    let (_, example) = readme_section()
        .split_once("```sh\n")
        .expect("the section opens its example");
    let (example, _) = example.split_once("\n```").expect("the example closes");
    example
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

/// The README's example builds the tools and the library's tests ahead of its first run. The two
/// commands are the launcher's and Cargo's words, of which the reader takes none: the usage holds
/// each once, whole between two backquotes, and every other word of it is held to the reader's
/// options. A space takes the place of each, so a word that touches it stays a word of its own.
#[test]
fn the_usage_names_the_options_the_reader_admits_and_no_other() {
    let example = readme_example().lines();
    let builds: Vec<&str> = example
        .take_while(|line| !line.starts_with("campaign "))
        .filter(|line| !line.starts_with('#'))
        .collect();
    assert_eq!(
        builds,
        [
            "bash scripts/tool.sh hardware-lane --help",
            "cargo test --locked -p kestrike --lib --no-run",
        ]
    );
    let mut usage = text();
    for build in builds {
        let whole = format!("`{build}`");
        let found = usage.matches(&whole).count();
        assert_eq!(found, 1, "the usage holds {whole} {found} times");
        usage = usage.replacen(&whole, " ", 1);
    }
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

/// The lane's custody text of a group that it stopped and sent no SIGKILL, with `N` for the group.
const STOPPED: &str = "held: process group N stopped until an operator contains it";

/// What each text says behind [`STOPPED`], in this order: the prohibition, directly behind it, that
/// the line's absence clears nothing, the stop of the host that no guest's shutdown comes ahead of,
/// what holds where nobody can make one, and last the clearing.
const BEHIND: [&str; 6] = [
    "`, end no process of group N",
    "The absence of that line clears nothing",
    "take the host out of use",
    "stop the instance from outside, and skip the guest's shutdown: on EC2 the member `SkipOsShutdown` of `StopInstances`, set to true. `Force` alone asks the guest to shut down first",
    "Where you can make no such stop, leave the host out of use and the group as it is",
    "Clear the custody directory",
];

/// The end of a process frees its memory, and a device of a stopped case may still write into it.
/// So behind its opening on a held run each text quotes the lane's words on a stopped group ahead
/// of its first word on ending anything, and holds [`BEHIND`] behind them.
#[test]
fn each_text_names_a_group_the_lane_stopped_ahead_of_ending_anything() {
    let readme = ("the README", readme_section().to_owned());
    for ((name, text), opening) in [readme, ("the usage", text())]
        .into_iter()
        .zip(["release the host first:", "While a held run has no"])
    {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let (_, steps) = flat
            .split_once(opening)
            .unwrap_or_else(|| panic!("{name} lacks `{opening}`"));
        let steps = steps.to_lowercase();
        let (named, ends) = (steps.find(&STOPPED.to_lowercase()), steps.find(" end "));
        let behind = BEHIND.map(|words| steps.find(&words.to_lowercase()));
        let directly = named.map(|at| at + STOPPED.len()) == behind[0];
        assert!(
            named.is_some() && named < ends && directly && behind.is_sorted(),
            "{name} names `{STOPPED}` at {named:?}, ends something at {ends:?} and holds \
             {BEHIND:?} at {behind:?}"
        );
    }
}

/// The lane names the seconds of a profile's cases, which count no build, and no check holds the
/// grace to a case's grace. The rows of `--wall` and `--grace` therefore add seconds to each, ten
/// minutes or more and a minute or more, and the sweep of the README's example follows both rows:
/// over the number that the example names for the lane, and over the longest grace of the profile's
/// cases. Both texts promise each addition in the same words, the wall's `or more`. The example's
/// number of the lane is held from below alone: it is more than the deadlines and graces that the
/// default manifest states for a role, since the lane counts each case's close as well.
#[test]
fn the_readme_s_sweep_gives_the_lane_s_number_ten_minutes_and_a_case_s_grace_a_minute() {
    let example = readme_example().replace("\\\n", " ");
    let sweep: Vec<&str> = example
        .lines()
        .find(|line| line.starts_with("campaign hardware run ") && !line.contains("--operator"))
        .expect("the example runs a sweep")
        .split_whitespace()
        .collect();
    let given = |name: &str| {
        let at = sweep.iter().position(|word| *word == name);
        at.and_then(|at| sweep.get(at + 1).copied())
            .unwrap_or_else(|| panic!("the sweep gives no `{name}`"))
    };
    let seconds = |name: &str| given(name).parse::<f64>().expect("an option of seconds");
    let (profile, wall, grace) = (given("--profile"), seconds("--wall"), seconds("--grace"));
    let named = example.split_once("need up to ").and_then(|(_, rest)| {
        let (seconds, _) = rest.split_once(" s")?;
        seconds.parse::<f64>().ok()
    });
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = std::fs::read(manifest.join(DEFAULT_MANIFEST)).expect("the default manifest");
    let manifest: serde_json::Value = serde_json::from_slice(&manifest).expect("a JSON manifest");
    let roles = manifest["profiles"][profile]["roles"]
        .as_object()
        .expect("the manifest holds the roles of the example's profile");
    let (mut stated, mut longest) = (0.0_f64, 0.0_f64);
    for role in roles.values() {
        let cases = role["cases"].as_array().expect("a role lists its cases");
        let of = |member: &'static str| {
            let stated = cases.iter().map(move |case| case[member].as_f64());
            stated.map(|seconds| seconds.expect("a case states its seconds"))
        };
        stated = stated.max(of("deadline").chain(of("grace")).sum());
        longest = of("grace").fold(longest, f64::max);
    }
    let added = |name: &str| {
        let row = format!("| `{name}` |");
        let row = readme_section()
            .lines()
            .find(|line| line.starts_with(&row))?;
        let (_, seconds) = row.trim_end_matches(" |").rsplit_once("plus ")?;
        seconds.split(' ').next()?.parse::<f64>().ok()
    };
    let (over_wall, over_grace) = (added("--wall"), added("--grace"));
    let section = readme_section().replace('\n', " ");
    let promise = |over: f64, more: &str| {
        let words = format!("plus {over} seconds{more}");
        over >= 60.0 && section.contains(&words) && text().contains(&words)
    };
    let wall_follows = named.zip(over_wall).is_some_and(|(named, over)| {
        over >= 600.0 && promise(over, " or more") && named > stated && wall >= named + over
    });
    let grace_follows = over_grace.is_some_and(|over| promise(over, "") && grace >= longest + over);
    assert!(
        wall_follows && grace_follows,
        "the sweep of {profile} gives `--wall {wall}` and `--grace {grace}`, where the rows add \
         {over_wall:?} and {over_grace:?} s, the example names {named:?} s for the lane, a role's \
         cases state {stated} s of deadlines and graces, and the longest grace of a case is \
         {longest} s; each text is to promise both as `plus N seconds`, the wall's `or more`"
    );
}
