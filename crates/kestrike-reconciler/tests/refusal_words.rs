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

#[path = "support/core_limit.rs"]
#[allow(
    dead_code,
    reason = "this target compares no line of the core limit by itself"
)]
mod core_limit;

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
    let rows: [(&[&str], Value, &str, &str); 35] = [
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
            "`owner.window` must be above 0",
        ),
        (
            &["owner", "retry_max"],
            json!(0),
            "Bounds(Zero(RetryMax))",
            "`owner.retry_max` must be above 0",
        ),
        (
            &["owner", "registrant_max"],
            json!(0),
            "Bounds(Zero(RegistrantMax))",
            "`owner.registrant_max` must be above 0",
        ),
        (
            &["owner", "report_deadline"],
            json!(0),
            "Bounds(Zero(ReportDeadline))",
            "`owner.report_deadline` must be above 0",
        ),
        (
            &["owner", "report_period"],
            json!(0),
            "Bounds(Zero(ReportPeriod))",
            "`owner.report_period` must be above 0",
        ),
        (
            &["owner", "window"],
            json!(34),
            "Bounds(WindowTooShort)",
            "`owner.window` must be above the larger of `owner.report_period` and `owner.report_deadline`, plus \
             `owner.report_deadline` plus `owner.clock_error`",
        ),
        (
            &["owner", "clock_error"],
            json!(u64::MAX),
            "Bounds(Overflow)",
            "the larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` and \
             `owner.clock_error`, must fit 64 bits",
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
            "the larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` and \
             `owner.clock_error`, must fit 64 bits",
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
            json!(189_396_412),
            "WindowSettle",
            "`owner.window` times 1226000 must be below `detach_settle_us` times 774000: raise \
             `detach_settle_us`, or lower each owner's window and `owner.window` with it",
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

/// Standard error and the exit status of `word` over `config`. `report` takes the path of a report file behind
/// its configuration, which a refused load does not read. A `run` whose hard core limit stays at zero writes
/// one line ahead of its refusal, and the text of a `run` begins behind it.
fn worded(word: &str, config: &Path) -> (Option<i32>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
    command.args([word, "--config"]).arg(config);
    if word == "report" {
        command.arg(config.with_file_name("report"));
    }
    let output = command.output().unwrap();
    let printed = String::from_utf8(output.stderr).unwrap();
    assert!(output.stdout.is_empty(), "{word}: {printed}");
    let printed = match word {
        "run" => core_limit::behind_core_line(printed),
        _ => printed,
    };
    (output.status.code(), printed)
}

/// Each slip of one field is refused with a line that states the rule the field failed, and the five words that
/// load the files through one function print that line alike. No such line opens with `expected`, the opening
/// of a refused command line, which is written ahead of every read of a file; and none holds a word of the
/// parser's that the runbooks read as the mark of a line that can quote a value.
#[test]
fn each_word_that_loads_the_files_states_the_rule_a_slip_failed_in_one_line() {
    const NAME: &str = "configuration field \"name\": expected `region`, which ends in a digit, and behind it a \
                        zone's suffix, as the `a` of `us-east-1a`; the slip can stand in `region` or in `name`";
    const PAGES: &str = "configuration field \"pages\": expected a whole number from 1 to 65535";
    const INSTANCE: &str =
        "the instance of host 11: expected `i-` and 8 or 17 lowercase hexadecimal digits";
    type Edit = Box<dyn Fn(&mut Value)>;
    let field = |name: &'static str, value: Value| -> Edit {
        Box::new(move |config| config[name] = value.clone())
    };
    let host = |name: &'static str, value: Value| -> Edit {
        Box::new(move |directory| directory["hosts"][0][name] = value.clone())
    };
    let configuration: [(Edit, &str); 10] = [
        (
            field("state", json!("state")),
            "configuration field \"state\": expected an absolute path",
        ),
        (
            field("state", json!("/var/lib/kestrike\nreconciler")),
            "configuration field \"state\": expected a path with no control character",
        ),
        (
            field("writer", json!(0)),
            "configuration field \"writer\": expected a host number above 0",
        ),
        (
            field("region", json!("ZZ-FIXTURE-1")),
            "configuration field \"region\": expected 1 to 32 lowercase ASCII letters, digits and hyphens",
        ),
        (
            field("table", json!("ab")),
            "configuration field \"table\": expected 3 to 255 ASCII letters, digits, `_`, `-` and `.`",
        ),
        (field("name", json!("yy-other-1a")), NAME),
        (field("region", json!("zz-fixture")), NAME),
        (field("pages", json!(0)), PAGES),
        (field("pages", json!(70_000)), PAGES),
        (
            Box::new(|config| config["owner"]["window"] = json!(0)),
            "zone configuration refused: Bounds(Zero(Window)): `owner.window` must be above 0",
        ),
    ];
    let directory: [(Edit, &str); 7] = [
        (
            host("host", json!(0)),
            "host 0: expected a host number above 0",
        ),
        (
            Box::new(|directory| directory["shards"][0]["shard"] = json!(0)),
            "shard 0: expected a shard number above 0",
        ),
        (host("instance", json!("x-123")), INSTANCE),
        (host("instance", json!("i-XYZ")), INSTANCE),
        (
            host("state", json!("actve")),
            "the state of host 11: expected `active`, `draining` or `retired`",
        ),
        (
            Box::new(|directory| {
                directory["disks"] =
                    json!([{"host": 11, "volume": "vol-0", "reach": "attched", "units": 1}]);
            }),
            "the reach of a disk of host 11: expected `instance` or `attached`",
        ),
        (
            Box::new(|directory| directory["shards"] = json!([])),
            "`shards` lists no shard, and a configuration with no `population_cap` takes the count of `shards` \
             as its census cap, which must be above 0",
        ),
    ];
    let scratch = Scratch::new("refusal-rules");
    let listed = scratch.path().join("directory.json");
    let mut held = 0;
    let mut hold = |config: &Path, place: &str, cause: &str| {
        let line = format!("{place}{cause}");
        let expected = format!("kestrike-reconciler: {}: {line}\n", config.display());
        for word in ["init", "run", "verdict", "sealed", "report"] {
            assert_eq!(
                worded(word, config),
                (Some(2), expected.clone()),
                "{word}: {line}"
            );
            held += 1;
        }
        assert!(!line.starts_with("expected "), "{line}");
        // The cause is the program's own text. The paths ahead of it are the scratch directory's, whose
        // name the host gives, so they are held by the comparison above and not scanned.
        for word in ["invalid type", "invalid value", "unknown variant"] {
            assert!(!cause.contains(word), "{cause}");
        }
    };
    for (edit, line) in configuration {
        hold(&scratch.config(|config| edit(config)), "", line);
    }
    let config = scratch.config(|_| {});
    for (edit, cause) in directory {
        scratch.directory(|directory| edit(directory));
        hold(
            &config,
            &format!("directory file: {}: ", listed.display()),
            cause,
        );
    }
    assert_eq!(held, 85);
}

/// `run` over a configuration whose state directory does not stand names `init`, as its line over an empty
/// state directory does, and both end 4.
#[test]
fn run_ahead_of_init_names_init_over_an_absent_state_directory_as_over_an_empty_one() {
    const ACT: &str = "no watermark is recorded; run `init` only for the first reconciler the zone has had, and \
                       bring the recorded watermark into a directory whose zone has run before, on this host or \
                       another";
    let scratch = Scratch::new("refusal-absent");
    let config = scratch.config(|_| {});
    let state = scratch.path().join("state");
    let opening = format!("kestrike-reconciler: state directory {}: ", state.display());
    assert_eq!(
        worded("run", &config),
        (
            Some(4),
            format!("{opening}the directory is absent, so {ACT}\n")
        )
    );
    assert!(!state.exists());
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        worded("run", &config),
        (Some(4), format!("{opening}{ACT}\n"))
    );
}
