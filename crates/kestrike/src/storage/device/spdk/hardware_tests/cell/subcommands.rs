//! Each `kestrike-measure` subcommand shares its command handler with the corresponding ignored cell test, and the
//! shared handler exits the process with the command's status. A process the binary started launches its owner
//! units as `<executable> owner` or `<executable> kinds-owner`; a case's process launches them with libtest's words
//! for the owner case.

use std::ffi::OsString;

use super::{binding, commands, measure, merge, units};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Subcommand {
    Measure,
    Merge,
    Owner,
    Start,
    Stop,
    Fill,
    Check,
    KindsMeasure,
    KindsComposed,
    KindsOwner,
    KindsStart,
    KindsStop,
}

const CELL: &str = "storage::device::spdk::hardware_tests::cell";

impl Subcommand {
    pub(crate) const ALL: [Self; 12] = [
        Self::Measure,
        Self::Merge,
        Self::Owner,
        Self::Start,
        Self::Stop,
        Self::Fill,
        Self::Check,
        Self::KindsMeasure,
        Self::KindsComposed,
        Self::KindsOwner,
        Self::KindsStart,
        Self::KindsStop,
    ];

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Measure => "measure",
            Self::Merge => "merge",
            Self::Owner => "owner",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Fill => "fill",
            Self::Check => "check",
            Self::KindsMeasure => "kinds-measure",
            Self::KindsComposed => "kinds-composed",
            Self::KindsOwner => "kinds-owner",
            Self::KindsStart => "kinds-start",
            Self::KindsStop => "kinds-stop",
        }
    }

    pub(crate) const fn case(self) -> (&'static str, &'static str) {
        match self {
            Self::Measure => ("measure", "measure"),
            Self::Merge => ("merge", "merge"),
            Self::Owner => ("commands", "owner"),
            Self::Start => ("commands", "start"),
            Self::Stop => ("commands", "stop"),
            Self::Fill => ("commands", "fill"),
            Self::Check => ("commands", "check"),
            Self::KindsMeasure => ("binding::kinds", "measure"),
            Self::KindsComposed => ("plan_tests::composed::measure", "measure"),
            Self::KindsOwner => ("binding::kinds", "owner"),
            Self::KindsStart => ("binding::kinds", "start"),
            Self::KindsStop => ("binding::kinds", "stop"),
        }
    }

    pub(crate) fn case_name(self) -> String {
        let (module, name) = self.case();
        format!("{CELL}::{module}::{name}")
    }

    #[cfg_attr(
        test,
        expect(dead_code, reason = "the cases run each command through its own case")
    )]
    pub(crate) fn run(self) -> ! {
        match self {
            Self::Measure => measure::run(),
            Self::Merge => merge::run(),
            Self::Owner => commands::run(commands::owner_command),
            Self::Start => commands::run(commands::start_command),
            Self::Stop => commands::run(commands::stop_command),
            Self::Fill => commands::run(commands::fill_command),
            Self::Check => commands::run(commands::check_command),
            Self::KindsMeasure => binding::kinds_subcommand(Kinds::Measure),
            Self::KindsComposed => binding::kinds_subcommand(Kinds::Composed),
            Self::KindsOwner => binding::kinds_subcommand(Kinds::Owner),
            Self::KindsStart => binding::kinds_subcommand(Kinds::Start),
            Self::KindsStop => binding::kinds_subcommand(Kinds::Stop),
        }
    }
}

pub(crate) const LISTED: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    test,
    expect(dead_code, reason = "the cases run each command through its own case")
)]
pub(crate) enum Kinds {
    Measure,
    Composed,
    Owner,
    Start,
    Stop,
}

pub(crate) fn list() -> String {
    let words: Vec<&str> = Subcommand::ALL.iter().map(|sub| sub.word()).collect();
    format!(
        "kestrike-measure: give one subcommand of {}",
        words.join(", ")
    )
}

pub(crate) fn chosen(words: &[OsString]) -> Result<Subcommand, String> {
    let [word] = words else {
        return Err(list());
    };
    let named = Subcommand::ALL.into_iter().find(|sub| word == sub.word());
    named.ok_or_else(list)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Started {
    Binary,
    Case,
}

pub(crate) const fn started() -> Started {
    if cfg!(test) {
        Started::Case
    } else {
        Started::Binary
    }
}

const _: () = assert!(matches!(started(), Started::Case) == cfg!(test));

pub(crate) fn lane(case: &str, started: Started) -> Result<Vec<String>, String> {
    match started {
        Started::Binary => {
            let sub = Subcommand::ALL
                .into_iter()
                .find(|sub| sub.case_name() == case);
            match sub {
                Some(sub) => Ok(vec![sub.word().to_owned()]),
                None => Err(format!(
                    "{case} is the case of no subcommand of kestrike-measure"
                )),
            }
        }
        Started::Case => Ok(units::libtest_lane(case)),
    }
}

pub(crate) fn entered(
    arguments: impl Iterator<Item = OsString>,
) -> Result<Subcommand, (String, i32)> {
    let words: Vec<OsString> = arguments.skip(1).collect();
    chosen(&words).map_err(|list| (list, LISTED))
}

pub(crate) fn listed(list: &str, status: i32) -> ! {
    let _ignored = super::tools::limits_as_errors();
    super::said::entered();
    super::said::written(&list);
    std::process::exit(status)
}

#[cfg(not(test))]
pub fn main() -> ! {
    match entered(std::env::args_os()) {
        Ok(sub) => sub.run(),
        Err((list, status)) => listed(&list, status),
    }
}
