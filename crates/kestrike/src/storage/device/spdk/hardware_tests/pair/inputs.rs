//! The environment's inputs of the two cases, each read as a pure function of the variable's value, so a missing or
//! wrong input refuses ahead of the bound device and of every native call.

use std::time::Duration;

/// Names the holder's bound: the whole seconds its reads and writes stay in flight.
pub(super) const SECONDS: &str = "KESTRIKE_PAIR_HOLDER_SECONDS";
/// Names the non-holder's run.
pub(super) const RUN: &str = "KESTRIKE_PAIR_RUN";
/// The longest bound the holder takes, in seconds.
pub(super) const LONGEST: u64 = 3600;

/// How a withheld run reads its controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The pending attach as the owner's stage holds it: no driver is made, and the stop is the pending handle's.
    Pending,
    /// The driver the test-only conversion makes of the pending attach, for its witness and its controller event.
    Driver,
}

/// How a withheld run ends behind its check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// The stop, to its detach.
    Stop,
    /// A wait with the controller attached, for a kill of the process.
    Kill,
}

/// One run of the non-holder's case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    /// The withheld attach and the stage's check, with no install.
    Withheld(Form, End),
    /// The registration of this host's pair, with no withheld attach.
    Register,
}

impl Run {
    /// The run's word in [`RUN`] and on the `run` line.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Withheld(Form::Pending, End::Stop) => "pending-stop",
            Self::Withheld(Form::Driver, End::Stop) => "driver-stop",
            Self::Withheld(Form::Pending, End::Kill) => "pending-kill",
            Self::Withheld(Form::Driver, End::Kill) => "driver-kill",
            Self::Register => "register",
        }
    }
}

/// The run [`RUN`]'s value names.
///
/// # Errors
///
/// The refusal's text for an unset variable and for a value that is none of the five words.
pub(super) fn run(value: Option<&str>) -> Result<Run, String> {
    let runs = [
        Run::Withheld(Form::Pending, End::Stop),
        Run::Withheld(Form::Driver, End::Stop),
        Run::Withheld(Form::Pending, End::Kill),
        Run::Withheld(Form::Driver, End::Kill),
        Run::Register,
    ];
    let words = runs.map(Run::word).join(", ");
    let Some(value) = value else {
        return Err(format!("{RUN} is unset: it names one run of {words}"));
    };
    runs.into_iter()
        .find(|run| run.word() == value)
        .ok_or_else(|| format!("{RUN} is {value:?}: it names one run of {words}"))
}

#[unit_fixture]
/// The bound [`SECONDS`]' value gives.
///
/// # Errors
///
/// The refusal's text for an unset variable and for a value that is no whole number from 1 to [`LONGEST`].
pub(super) fn seconds(value: Option<&str>) -> Result<Duration, String> {
    let Some(value) = value else {
        return Err(format!(
            "{SECONDS} is unset: it gives the holder's bound in whole seconds, 1 to {LONGEST}"
        ));
    };
    match value.parse::<u64>() {
        Ok(seconds) if (1..=LONGEST).contains(&seconds) => Ok(Duration::from_secs(seconds)),
        _ => Err(format!(
            "{SECONDS} is {value:?}: it gives the holder's bound in whole seconds, 1 to {LONGEST}"
        )),
    }
}

#[test]
fn each_run_word_names_its_run_and_every_other_value_refuses_by_name() {
    for word in [
        "pending-stop",
        "driver-stop",
        "pending-kill",
        "driver-kill",
        "register",
    ] {
        assert_eq!(run(Some(word)).map(Run::word), Ok(word));
    }
    assert_eq!(
        run(Some("driver-kill")),
        Ok(Run::Withheld(Form::Driver, End::Kill))
    );
    let words = "pending-stop, driver-stop, pending-kill, driver-kill, register";
    assert_eq!(
        run(None),
        Err(format!(
            "KESTRIKE_PAIR_RUN is unset: it names one run of {words}"
        ))
    );
    for wrong in ["", "install", "Register", "pending-stop ", "stop"] {
        assert_eq!(
            run(Some(wrong)),
            Err(format!(
                "KESTRIKE_PAIR_RUN is {wrong:?}: it names one run of {words}"
            ))
        );
    }
}

#[test]
fn the_holder_s_bound_is_a_whole_number_of_seconds_within_its_range() {
    assert_eq!(seconds(Some("1")), Ok(Duration::from_secs(1)));
    assert_eq!(seconds(Some("3600")), Ok(Duration::from_secs(3600)));
    let rule = "it gives the holder's bound in whole seconds, 1 to 3600";
    assert_eq!(
        seconds(None),
        Err(format!("KESTRIKE_PAIR_HOLDER_SECONDS is unset: {rule}"))
    );
    for wrong in ["", "0", "3601", "-1", "1.5", "60s", " 60"] {
        assert_eq!(
            seconds(Some(wrong)),
            Err(format!("KESTRIKE_PAIR_HOLDER_SECONDS is {wrong:?}: {rule}"))
        );
    }
}
