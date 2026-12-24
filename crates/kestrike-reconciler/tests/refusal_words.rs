#[path = "../src/fixture.rs"]
#[allow(
    dead_code,
    reason = "the cases write the fixture files and call no cleanup of their own"
)]
mod fixture;

#[path = "../../kestrike/src/scratch.rs"]
#[allow(
    dead_code,
    reason = "the fixture makes its directories under the system temporary directory with `own_dir` alone"
)]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
mod local_fs;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use fixture::Scratch;
use serde_json::{Value, json};

fn refused(config: &Path, case: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"))
        .args(["init", "--config"])
        .arg(config)
        .output()
        .unwrap();
    let printed = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(2), "{case}: {printed}");
    assert!(output.stdout.is_empty(), "{case}: {printed}");
    let opening = format!("kestrike-reconciler: {}: ", config.display());
    let line = printed
        .strip_prefix(&opening)
        .and_then(|line| line.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{case}: no line on the configuration's path: {printed}"));
    assert!(
        !line.contains('\n'),
        "{case}: more than one line: {printed}"
    );
    line.to_owned()
}

/// `member` is a path of members from the configuration's root. A stated word matches a whole word of the
/// requirement, so `1` and `1000` match distinct bounds.
fn assert_states(scratch: &Scratch, member: &[&str], value: Value, name: &str, states: &[&str]) {
    let config = scratch.config(|config| {
        let (last, parents) = member.split_last().unwrap();
        let holder = parents.iter().fold(config, |at, parent| &mut at[*parent]);
        holder[*last] = value;
    });
    let line = refused(&config, name);
    let opening = format!("zone configuration refused: {name}: ");
    let requirement = line
        .strip_prefix(&opening)
        .unwrap_or_else(|| panic!("{name}: the line states no requirement: {line}"));
    for stated in states {
        let found = requirement
            .split(|c: char| c.is_whitespace() || c == ',')
            .any(|word| word == *stated);
        assert!(found, "{name}: {requirement:?} does not state {stated}");
    }
}

fn camel_case(member: &str) -> String {
    let camel = |word: &str| {
        let (first, rest) = word.split_at(1);
        first.to_uppercase() + rest
    };
    member.split('_').map(camel).collect()
}

#[test]
fn a_refused_zone_value_states_the_members_and_bounds_of_its_requirement() {
    let hold = |numerator: u32| json!({ "numerator": numerator, "denominator": 4 });
    let above_a_third = || json!(u64::MAX / 3 + 1);
    let rows: [(&[&str], Value, &str, &[&str]); 24] = [
        (&["name"], json!("US-EAST-1A"), "Name", &["`name`", "63"]),
        (
            &["owner", "window"],
            json!(0),
            "Bounds(Zero(Window))",
            &["`owner`"],
        ),
        (
            &["owner", "registrant_max"],
            json!(2),
            "PairCap",
            &["`owner.registrant_max`", "3"],
        ),
        (
            &["replacement", "slots"],
            json!(1),
            "Layout(TooFewSlots { slots: 1 })",
            &["`replacement`"],
        ),
        (
            &["fresh_periods"],
            json!(1),
            "FreshPeriods",
            &["`fresh_periods`", "2"],
        ),
        (
            &["silent_periods"],
            json!(3),
            "SilentPeriods",
            &["`silent_periods`", "`fresh_periods`"],
        ),
        (
            &["loss_ticks"],
            json!(1),
            "LossTicks",
            &["`loss_ticks`", "2"],
        ),
        (&["tick_us"], json!(10), "TickFloor", &["`tick_us`", "1000"]),
        (
            &["tick_us"],
            json!(10_000_001),
            "Tick",
            &["`tick_us`", "`report_period_us`"],
        ),
        (
            &["stopped_dwell_us"],
            json!(600_000_000),
            "Dwell(StoppedDwellUs)",
            &["`stopped_dwell_us`", "`standby_target_us`"],
        ),
        (
            &["impaired_dwell_us"],
            json!(600_000_000),
            "Dwell(ImpairedDwellUs)",
            &["`impaired_dwell_us`", "`standby_target_us`"],
        ),
        (
            &["absent_ticks"],
            json!(61),
            "Dwell(AbsentTicks)",
            &["`absent_ticks`", "`tick_us`", "`standby_target_us`"],
        ),
        (
            &["loss_ticks"],
            json!(61),
            "Dwell(LossTicks)",
            &["`loss_ticks`", "`tick_us`", "`standby_target_us`"],
        ),
        (
            &["attach_stuck_us"],
            json!(30_000_000),
            "AttachStuck",
            &["`attach_stuck_us`", "`attach_settle_us`"],
        ),
        (
            &["detach_settle_us"],
            json!(120_000_000),
            "DetachSettle",
            &["`detach_settle_us`", "120000000"],
        ),
        (
            &["detach_settle_us"],
            above_a_third(),
            "FenceBound",
            &["`detach_settle_us`", "3"],
        ),
        (
            &["debt_max_us"],
            json!(300_000_000),
            "DebtMax",
            &["`debt_max_us`", "`detach_settle_us`"],
        ),
        (
            &["create_backoff_max_us"],
            json!(59_999_999),
            "Backoff",
            &["`create_backoff_max_us`", "`create_backoff_us`"],
        ),
        (
            &["create_attempts_max"],
            json!(u32::MAX),
            "CreateAttempts",
            &["`create_attempts_max`", "4294967295"],
        ),
        (&["host_hold"], hold(4), "HostHold", &["`host_hold`", "1"]),
        (
            &["population_cap"],
            json!(u64::MAX),
            "PopulationCap",
            &["`population_cap`", "4096"],
        ),
        (
            &["calls_per_tick"],
            json!(4),
            "Calls",
            &["`calls_per_tick`", "`enroll_inflight_max`"],
        ),
        (
            &["report_period_us"],
            above_a_third(),
            "Overflow",
            &["`fresh_periods`", "`silent_periods`", "`report_period_us`"],
        ),
        (
            &["silent_periods"],
            json!(60),
            "Silence",
            &[
                "`silent_periods`",
                "`report_period_us`",
                "`standby_target_us`",
            ],
        ),
    ];
    let scratch = Scratch::new("refusal-words");
    for (member, value, name, states) in rows {
        assert_states(&scratch, member, value, name, states);
    }
}

#[test]
fn a_zero_value_states_the_member_the_file_gave_it_under() {
    let members = [
        "report_period_us",
        "tick_us",
        "fresh_periods",
        "silent_periods",
        "stopped_dwell_us",
        "impaired_dwell_us",
        "absent_ticks",
        "loss_ticks",
        "attach_settle_us",
        "attach_stuck_us",
        "detach_settle_us",
        "debt_max_us",
        "enroll_stuck_us",
        "create_settle_us",
        "standby_target_us",
        "replacements_inflight_max",
        "create_attempts_max",
        "create_backoff_us",
        "create_backoff_max_us",
        "enroll_inflight_max",
        "attach_starts_per_window",
        "attach_window_us",
        "host_hold",
        "standbys_per_host_max",
        "population_cap",
        "writes_per_tick",
        "calls_per_tick",
    ];
    let scratch = Scratch::new("refusal-zero");
    for member in members {
        let zero = match member {
            "host_hold" => json!({ "numerator": 0, "denominator": 4 }),
            _ => json!(0),
        };
        let name = format!("Zero({})", camel_case(member));
        let stated = format!("`{member}`");
        assert_states(&scratch, &[member], zero, &name, &[&stated, "0"]);
    }
}

#[test]
fn a_refused_directory_or_status_key_file_is_named_by_its_path() {
    const DIRECTORY: &str = "directory.json";
    const KEY: &str = "status.key";
    let rewrite = |name: &'static str, text: String| {
        move |scratch: &Scratch| {
            scratch.write(name, &text);
        }
    };
    let remove = |name: &'static str| {
        move |scratch: &Scratch| fs::remove_file(scratch.path().join(name)).unwrap()
    };
    let shared = |scratch: &Scratch| {
        let mode = fs::Permissions::from_mode(0o644);
        fs::set_permissions(scratch.path().join(DIRECTORY), mode).unwrap();
    };
    let other_zone = |scratch: &Scratch| {
        scratch.directory(|directory| directory["zone"] = json!(2));
    };
    let text = fixture::DIRECTORY;
    type Fault = Box<dyn Fn(&Scratch)>;
    let faults: [(&str, &str, Fault, &str); 9] = [
        (
            "directory file",
            DIRECTORY,
            Box::new(remove(DIRECTORY)),
            "No such file or directory (os error 2)",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(rewrite(DIRECTORY, text.replacen(':', ";", 1))),
            "expected `:` at line 2 column 11",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(rewrite(
                DIRECTORY,
                text.replacen("\"version\"", "\"versoin\"", 1),
            )),
            "an unknown field at line 3 column 11",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(shared),
            "a key file must belong to this process's user and grant no group or other permission",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(rewrite(DIRECTORY, String::new())),
            "EOF while parsing a value at line 1 column 0",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(rewrite(DIRECTORY, text[..300].to_owned())),
            "EOF while parsing a string at line 9 column 82",
        ),
        (
            "directory file",
            DIRECTORY,
            Box::new(other_zone),
            "zone 2, the configuration's zone is 1",
        ),
        (
            "status key file",
            KEY,
            Box::new(remove(KEY)),
            "No such file or directory (os error 2)",
        ),
        (
            "status key file",
            KEY,
            Box::new(rewrite(KEY, "no key\n".to_owned())),
            "expected 64 lowercase hexadecimal digits",
        ),
    ];
    let scratch = Scratch::new("refusal-files");
    for (label, file, fault, cause) in faults {
        let config = scratch.config(|_| {});
        fault(&scratch);
        let path = scratch.path().join(file);
        assert_eq!(
            refused(&config, cause),
            format!("{label}: {}: {cause}", path.display())
        );
    }
    for (member, label) in [
        ("directory", "directory file"),
        ("status_key", "status key file"),
    ] {
        let config = scratch.config(|config| config[member] = json!("relative/file"));
        assert_eq!(
            refused(&config, member),
            format!("{label}: the path is not absolute")
        );
    }
}
