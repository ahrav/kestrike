use super::{Command, EXIT_CONFIG, EXIT_STATE, EXIT_WITHDRAWN, parse};

const UNIT: &str = include_str!("../kestrike-reconciler.service");

/// The value of the one line `name=value` of the shipped unit file.
fn setting(name: &str) -> &'static str {
    let mut values = UNIT
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| *key == name)
        .map(|(_, value)| value);
    let value = values
        .next()
        .unwrap_or_else(|| panic!("the unit holds no {name}"));
    assert!(values.next().is_none(), "the unit holds {name} twice");
    value
}

#[test]
fn the_unit_starts_a_command_line_that_parses_as_run() {
    let words: Vec<String> = setting("ExecStart")
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect();
    assert!(
        matches!(parse(&words), Ok(Command::Run { .. })),
        "{words:?}"
    );
}

#[test]
fn the_unit_restarts_every_exit_but_the_three_that_wait_for_an_operator() {
    assert_eq!(setting("Restart"), "always");
    let kept: Vec<u8> = setting("RestartPreventExitStatus")
        .split_whitespace()
        .map(|code| code.parse().unwrap())
        .collect();
    assert_eq!(kept, [EXIT_CONFIG, EXIT_WITHDRAWN, EXIT_STATE]);
}
