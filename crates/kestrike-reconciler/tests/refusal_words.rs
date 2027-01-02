#[path = "../src/fixture.rs"]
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

/// `member` is a path of members from the configuration's root.
fn assert_requirement(
    scratch: &Scratch,
    member: &[&str],
    value: Value,
    name: &str,
    requirement: &str,
) {
    let config = scratch.config(|config| {
        let (last, parents) = member.split_last().unwrap();
        let holder = parents.iter().fold(config, |at, parent| &mut at[*parent]);
        holder[*last] = value;
    });
    assert_eq!(
        refused(&config, name),
        format!("zone configuration refused: {name}: {requirement}")
    );
}

fn camel_case(member: &str) -> String {
    let camel = |word: &str| {
        let (first, rest) = word.split_at(1);
        first.to_uppercase() + rest
    };
    member.split('_').map(camel).collect()
}

#[test]
fn a_refused_zone_value_states_the_requirement_of_the_check_it_fails() {
    let hold = |numerator: u32| json!({ "numerator": numerator, "denominator": 4 });
    let above_a_third = || json!(u64::MAX / 3 + 1);
    let rows: [(&[&str], Value, &str, &str); 29] = [
        (
            &["name"],
            json!("US-EAST-1A"),
            "Name",
            "`name` must be 1 to 63 bytes of ASCII lowercase letters, digits and `-`",
        ),
        (
            &["owner", "window"],
            json!(0),
            "Bounds(Zero(Window))",
            "`owner` refused: Zero(Window)",
        ),
        (
            &["owner", "window"],
            json!(35),
            "Bounds(WindowTooShort)",
            "`owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, plus \
             `owner.report_deadline` plus `owner.clock_error`",
        ),
        (
            &["owner", "report_deadline"],
            json!(u64::MAX),
            "Bounds(Overflow)",
            "`owner` refused: Overflow",
        ),
        (
            &["owner", "registrant_max"],
            json!(2),
            "PairCap",
            "`owner.registrant_max` must be 3 or more",
        ),
        (
            &["fresh_periods"],
            json!(1),
            "FreshPeriods",
            "`fresh_periods` must be 2 or more",
        ),
        (
            &["silent_periods"],
            json!(3),
            "SilentPeriods",
            "`silent_periods` must be above `fresh_periods`",
        ),
        (
            &["loss_ticks"],
            json!(1),
            "LossTicks",
            "`loss_ticks` must be 2 or more",
        ),
        (
            &["tick_us"],
            json!(10),
            "TickFloor",
            "`tick_us` must be at least 1000",
        ),
        (
            &["tick_us"],
            json!(10_000_001),
            "Tick",
            "`tick_us` must be at most `report_period_us`",
        ),
        (
            &["stopped_dwell_us"],
            json!(600_000_000),
            "Dwell(StoppedDwellUs)",
            "`stopped_dwell_us` must be below `standby_target_us`",
        ),
        (
            &["impaired_dwell_us"],
            json!(600_000_000),
            "Dwell(ImpairedDwellUs)",
            "`impaired_dwell_us` must be below `standby_target_us`",
        ),
        (
            &["absent_ticks"],
            json!(61),
            "Dwell(AbsentTicks)",
            "`absent_ticks` less one, times `tick_us`, must be below `standby_target_us`",
        ),
        (
            &["loss_ticks"],
            json!(61),
            "Dwell(LossTicks)",
            "`loss_ticks` less one, times `tick_us`, must be below `standby_target_us`",
        ),
        (
            &["attach_stuck_us"],
            json!(30_000_000),
            "AttachStuck",
            "`attach_stuck_us` must be above `attach_settle_us`",
        ),
        (
            &["detach_settle_us"],
            json!(130_000_000),
            "DetachSettle",
            "`detach_settle_us` must be above 120000000 plus `tick_us`",
        ),
        (
            &["detach_settle_us"],
            above_a_third(),
            "FenceBound",
            "`detach_settle_us` times 3 must fit 64 bits",
        ),
        (
            &["owner", "window"],
            json!(75_758_565),
            "WindowFloor",
            "`owner.window` times 1226000 must be below 120000000 times 774000: lower each owner's window and \
             `owner.window` with it, and keep it above the \
             larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
             `owner.clock_error`; where no window holds both, first lower the larger of `owner.report_deadline` \
             and `owner.report_period`, the deadline where they are equal, and `owner.clock_error` where the sum \
             still leaves no window, at each owner as well",
        ),
        (
            &["debt_max_us"],
            json!(300_000_000),
            "DebtMax",
            "`debt_max_us` must be above `detach_settle_us`",
        ),
        (
            &["create_backoff_max_us"],
            json!(59_999_999),
            "Backoff",
            "`create_backoff_max_us` must be at least `create_backoff_us`",
        ),
        (
            &["create_attempts_max"],
            json!(u32::MAX),
            "CreateAttempts",
            "`create_attempts_max` must be below 4294967295",
        ),
        (
            &["host_hold"],
            hold(4),
            "HostHold",
            "`host_hold` must be below 1",
        ),
        (
            &["population_cap"],
            json!(u64::MAX),
            "PopulationCap",
            "`population_cap` must be at most 4096",
        ),
        (
            &["calls_per_tick"],
            json!(4),
            "Calls",
            "`calls_per_tick` must be above `enroll_inflight_max`",
        ),
        (
            &["report_period_us"],
            above_a_third(),
            "Overflow",
            "`fresh_periods` and `silent_periods`, each times `report_period_us`, must fit 64 bits",
        ),
        (
            &["silent_periods"],
            json!(60),
            "Silence",
            "`silent_periods` times `report_period_us` must be below `standby_target_us`",
        ),
        (
            &["detach_settle_us"],
            json!(300_000_000_000_u64),
            "Dwell(DetachSettleUs)",
            "`detach_settle_us` must be below `standby_target_us`",
        ),
        (
            &["create_settle_us"],
            json!(300_000_000_000_u64),
            "Dwell(CreateSettleUs)",
            "`create_settle_us` must be below `standby_target_us`",
        ),
        (
            &["enroll_stuck_us"],
            json!(300_000),
            "EnrollStuck",
            "`enroll_stuck_us` must be above 63000000",
        ),
    ];
    let scratch = Scratch::new("refusal-words");
    for (member, value, name, requirement) in rows {
        assert_requirement(&scratch, member, value, name, requirement);
    }
    let floored = scratch.config(|config| {
        config["tick_us"] = json!(1_000_000);
        config["report_period_us"] = json!(3_000_000);
    });
    assert_eq!(
        refused(&floored, "ReportPeriod"),
        "zone configuration refused: ReportPeriod: `report_period_us` must be above 3000000"
    );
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
        let name = format!("Zero({})", camel_case(member));
        let (zero, requirement) = match member {
            "host_hold" => (
                json!({ "numerator": 0, "denominator": 4 }),
                "both terms of `host_hold` must be above 0".to_owned(),
            ),
            _ => (json!(0), format!("`{member}` must be above 0")),
        };
        assert_requirement(&scratch, &[member], zero, &name, &requirement);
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
