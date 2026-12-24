pub const COMMANDS: &str = "usage: campaign <command> [<option> <value>]...\n\
commands: admit calibrate collect configure confirm corpus dispatch dispose findings fuzz \
fuzz-status report show status sweep sweep-status triage\n\
`campaign <command> --help` prints the options of one of these commands.\n\
other commands, each with its own arguments: sim, hardware, hardware-gate, gate, admission-probe";

pub(super) const FLAGS: [&str; 3] = ["--explore", "--dry-run", "--summary"];

pub(super) fn line(command: &str, keys: &[&str]) -> String {
    let mut line = format!("usage: campaign {command}");
    for key in keys {
        line.push(' ');
        line.push_str(key);
        if *key == "--set" {
            line.push_str(" KEY=COUNT");
        } else if !FLAGS.contains(key) {
            line.push_str(" VALUE");
        }
    }
    line
}
