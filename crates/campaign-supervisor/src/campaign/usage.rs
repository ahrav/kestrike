pub const COMMANDS: &str = "usage: campaign <command> [<option> <value>]...\n\
commands: admit calibrate collect configure confirm corpus dispatch dispose findings fuzz \
fuzz-status report show status sweep sweep-status triage\n\
`campaign <command> --help` prints the options of one of these commands.\n\
other commands, each with its own arguments: sim, hardware, hardware-gate, gate, admission-probe";

pub(super) const FLAGS: [&str; 3] = ["--explore", "--dry-run", "--summary"];

/// What the value of `key` is, as a usage line names it: its kind and,
/// for a size or a length of time, its unit.
fn takes(key: &str) -> &'static str {
    match key {
        "--state" | "--root" | "--archive" | "--cgroup-root" => "DIR",
        "--memory" => "BYTES",
        "--batch" | "--wall" | "--for" | "--poll" | "--kill-wait" | "--watchdog" => "SECONDS",
        "--workers" | "--slots" | "--processes" | "--run" | "--max-attempts" => "N",
        "--campaign" | "--profile" | "--disposition" => "NAME",
        "--profiles" => "NAME[,NAME...]",
        "--finding" => "FINDING_ID",
        "--evidence" => "TEXT",
        "--scope" => "own",
        "--verdict" => "TOKEN",
        "--set" => "KEY=COUNT",
        _ => "VALUE",
    }
}

pub(super) fn line(command: &str, keys: &[&str]) -> String {
    let mut line = format!("usage: campaign {command}");
    for key in keys {
        line.push(' ');
        line.push_str(key);
        if !FLAGS.contains(key) {
            line.push(' ');
            line.push_str(takes(key));
        }
    }
    line
}
