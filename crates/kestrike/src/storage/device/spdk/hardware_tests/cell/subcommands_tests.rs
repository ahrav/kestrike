use std::ffi::OsString;

use super::subcommands::{LISTED, Started, Subcommand, chosen, entered, lane, list, started};
use super::units;

const WORDS: [&str; 11] = [
    "measure",
    "merge",
    "owner",
    "start",
    "stop",
    "fill",
    "check",
    "kinds-measure",
    "kinds-owner",
    "kinds-start",
    "kinds-stop",
];

fn words(given: &[&str]) -> Vec<OsString> {
    given.iter().map(OsString::from).collect()
}

#[test]
fn each_word_names_its_subcommand_and_that_subcommand_names_the_case_of_its_command() {
    let named: Vec<&str> = Subcommand::ALL.iter().map(|sub| sub.word()).collect();
    assert_eq!(named, WORDS);
    let cases = [
        "measure::measure",
        "merge::merge",
        "commands::owner",
        "commands::start",
        "commands::stop",
        "commands::fill",
        "commands::check",
        "binding::kinds::measure",
        "binding::kinds::owner",
        "binding::kinds::start",
        "binding::kinds::stop",
    ];
    for (sub, case) in Subcommand::ALL.into_iter().zip(cases) {
        assert_eq!(chosen(&words(&[sub.word()])), Ok(sub), "{}", sub.word());
        let full = format!("storage::device::spdk::hardware_tests::cell::{case}");
        assert_eq!(sub.case_name(), full, "{}", sub.word());
    }
    assert_eq!(Subcommand::Owner.case_name(), units::OWNER_CASE);
}

#[test]
fn no_word_another_word_or_a_second_word_gives_the_list_with_the_usage_status() {
    let listed = list();
    assert_eq!(
        listed,
        format!(
            "kestrike-measure: give one subcommand of {}",
            WORDS.join(", ")
        )
    );
    let refused: [&[&str]; 7] = [
        &[],
        &["measures"],
        &["Measure"],
        &["--exact"],
        &[""],
        &["measure", "measure"],
        &["owner", "--nocapture"],
    ];
    for given in refused {
        assert_eq!(chosen(&words(given)), Err(listed.clone()), "{given:?}");
    }
    assert_eq!(LISTED, 2);
}

#[test]
fn an_owner_unit_runs_the_subcommand_in_the_binary_s_form_and_the_exact_case_in_a_case_s() {
    let launch = (&[][..], &[][..]);
    for (owner, word) in [
        (units::OWNER_CASE, "owner"),
        (Subcommand::KindsOwner.case_name().as_str(), "kinds-owner"),
    ] {
        let binary = units::cased_words(
            "unit",
            1,
            launch,
            "/x/kestrike-measure",
            (owner, Started::Binary),
        )
        .unwrap();
        let at = binary
            .iter()
            .position(|said| said == "/x/kestrike-measure")
            .unwrap();
        assert_eq!(binary[at + 1..], [word.to_owned()], "{owner}");
        let case = units::cased_words(
            "unit",
            1,
            launch,
            "/x/kestrike-test",
            (owner, Started::Case),
        )
        .unwrap();
        let at = case
            .iter()
            .position(|said| said == "/x/kestrike-test")
            .unwrap();
        let libtest = [
            "--exact",
            owner,
            "--test-threads=1",
            "--ignored",
            "--nocapture",
        ];
        assert_eq!(case[at + 1..], libtest.map(str::to_owned), "{owner}");
        assert_eq!(binary[..at], case[..at], "{owner}");
    }
    assert_eq!(started(), Started::Case);
}

#[test]
fn a_binary_start_refuses_by_name_a_case_that_no_subcommand_runs() {
    let launch = (&[][..], &[][..]);
    for sub in Subcommand::ALL {
        let case = sub.case_name();
        assert_eq!(
            lane(&case, Started::Binary),
            Ok(vec![sub.word().to_owned()])
        );
        assert_eq!(lane(&case, Started::Case), Ok(units::libtest_lane(&case)));
    }
    let cell = "storage::device::spdk::hardware_tests::cell";
    assert!(chosen(&words(&[&format!("{cell}::commands::paired")])).is_err());
    for unnamed in [
        format!("{cell}::commands::paired"),
        format!("{cell}::commands::owner "),
        format!("{cell}::commands"),
        "owner".to_owned(),
        String::new(),
    ] {
        let refusal = format!("{unnamed} is the case of no subcommand of kestrike-measure");
        assert_eq!(
            lane(&unnamed, Started::Binary),
            Err(refusal.clone()),
            "{unnamed:?}"
        );
        let launched = units::cased_words(
            "unit",
            1,
            launch,
            "/x/kestrike-measure",
            (&unnamed, Started::Binary),
        );
        assert_eq!(launched, Err(refusal), "{unnamed:?}");
        assert_eq!(
            lane(&unnamed, Started::Case),
            Ok(units::libtest_lane(&unnamed))
        );
    }
}

#[test]
fn the_one_word_behind_the_program_s_name_enters_its_subcommand_and_other_arguments_the_list_with_status_2()
 {
    let entry = |given: &[&str]| entered(words(given).into_iter());
    for sub in Subcommand::ALL {
        assert_eq!(
            entry(&["/x/kestrike-measure", sub.word()]),
            Ok(sub),
            "{}",
            sub.word()
        );
        assert_eq!(
            entry(&[sub.word()]),
            Err((list(), 2)),
            "{} as the program's own name is no word",
            sub.word()
        );
    }
    let refused: [&[&str]; 5] = [
        &[],
        &["/x/kestrike-measure"],
        &["/x/kestrike-measure", "measures"],
        &["/x/kestrike-measure", "measure", "measure"],
        &["measure", "/x/kestrike-measure"],
    ];
    for given in refused {
        assert_eq!(entry(given), Err((list(), 2)), "{given:?}");
    }
}

fn between<'s>(source: &'s str, from: &str, to: &str) -> &'s str {
    assert_eq!(source.matches(from).count(), 1, "{from}");
    let rest = &source[source.find(from).expect("the opening") + from.len()..];
    &rest[..rest.find(to).unwrap_or_else(|| panic!("{from}: {to}"))]
}

fn ignored_case_call(source: &str, name: &str) -> String {
    let header = format!("fn {name}() {{\n");
    let call = between(source, &header, "\n}\n").trim();
    assert!(!call.contains('\n'), "{name} holds one statement: {call}");
    let ahead = &source[..source.find(&header).expect("the case")];
    let attributes = ahead.rsplit_once("#[test]\n").expect("a test").1;
    assert!(
        attributes.starts_with("#[ignore = \"") && attributes.matches('\n').count() == 1,
        "{name} is an ignored case: {attributes}"
    );
    call.strip_suffix(';').expect("a statement").to_owned()
}

#[test]
fn each_subcommand_s_arm_runs_the_one_call_of_the_ignored_case_it_names() {
    let sources = [
        ("measure", include_str!("measure.rs")),
        ("merge", include_str!("merge.rs")),
        ("commands", include_str!("commands.rs")),
        ("binding::kinds", include_str!("binding/kinds.rs")),
    ];
    let (mut arms, mut kinds_arms) = (Vec::new(), Vec::new());
    for sub in Subcommand::ALL {
        let (module, name) = sub.case();
        let (_, source) = sources
            .iter()
            .find(|(named, _)| *named == module)
            .expect("the case's module");
        let call = ignored_case_call(source, name);
        let variant = format!("{sub:?}");
        let arm = match module {
            "commands" => {
                let command = call
                    .strip_prefix("run(")
                    .and_then(|call| call.strip_suffix(')'));
                format!("commands::run(commands::{})", command.expect("a command"))
            }
            "binding::kinds" => {
                let kind = variant.strip_prefix("Kinds").expect("a kinds subcommand");
                kinds_arms.push(format!("        Kinds::{kind} => {call},"));
                format!("binding::kinds_subcommand(Kinds::{kind})")
            }
            module => format!("{module}::{call}"),
        };
        arms.push(format!("            Self::{variant} => {arm},"));
    }
    let run = between(
        include_str!("subcommands.rs"),
        "    pub(crate) fn run(self) -> ! {\n        match self {\n",
        "\n        }\n    }\n",
    );
    assert_eq!(run.lines().collect::<Vec<_>>(), arms);
    let dispatch = between(
        include_str!("binding/kinds.rs"),
        "pub(crate) fn kinds_subcommand(kinds: Kinds) -> ! {\n    match kinds {\n",
        "\n    }\n}\n",
    );
    assert_eq!(dispatch.lines().collect::<Vec<_>>(), kinds_arms);
}

#[test]
fn the_binary_s_entry_exits_with_the_list_s_status_and_start_submits_its_unit_in_the_started_form()
{
    let main = between(
        include_str!("subcommands.rs"),
        "#[cfg(not(test))]\npub fn main() -> ! {\n",
        "\n}\n",
    );
    let main: String = main.split_whitespace().collect();
    assert_eq!(
        main,
        concat!(
            "matchentered(std::env::args_os()){Ok(sub)=>sub.run(),Err((list,status))=>{",
            "let_ignored=super::tools::limits_as_errors();super::said::entered();",
            "super::said::written(&list);std::process::exit(status)}}"
        )
    );
    let commands = include_str!("commands.rs");
    let submitted = concat!(
        "    let lane = (binder.case(), super::subcommands::started());\n",
        "    let words = cased_words(&unit, base.limit_s, launch, executable, lane);\n",
        "    let ran = words\n",
        "        .map_err(Unlaunched::Unstarted)\n",
        "        .and_then(|words| units.run(&words));\n",
    );
    assert_eq!(commands.matches(submitted).count(), 1);
    assert_eq!(
        commands.matches("cased_words(").count(),
        1,
        "start submits each owner unit through the one call"
    );
}

#[test]
fn the_measure_and_merge_usage_texts_name_the_binary_s_word_behind_their_case_s_line() {
    let rows = [
        (Subcommand::Measure, super::inputs::USAGE),
        (Subcommand::Merge, super::merge::USAGE),
    ];
    for (sub, usage) in rows {
        let lines = format!(
            "\n  <test executable> --ignored --exact {} --nocapture\n  <binary> {}\n",
            sub.case_name(),
            sub.word()
        );
        assert_eq!(usage.matches(&lines).count(), 1, "{}", sub.word());
    }
    let exercise = super::exercise::USAGE;
    let named = "\n  <binary> <case>\nwhere <binary> is the measure binary, whose subcommands ";
    let listed = between(exercise, named, " run the cases of\ncell::commands.\n");
    let words: Vec<&str> = [
        Subcommand::Owner,
        Subcommand::Start,
        Subcommand::Fill,
        Subcommand::Stop,
        Subcommand::Check,
    ]
    .map(Subcommand::word)
    .to_vec();
    assert_eq!(
        listed
            .replace(" and ", ", ")
            .split(", ")
            .collect::<Vec<_>>(),
        words,
        "the exercise usage lists the words of the five subcommands of cell::commands"
    );
    for sub in Subcommand::ALL {
        let (module, name) = sub.case();
        assert_eq!(
            module == "commands",
            words.contains(&name) && words.contains(&sub.word()),
            "{}",
            sub.word()
        );
    }
}
