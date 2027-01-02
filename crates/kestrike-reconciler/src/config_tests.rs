use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use kestrike::bind::prepare_state_dir;
use kestrike::failover::arbiter::Partition;
use kestrike::failover::bounds::BoundsError;
use kestrike::failover::records::Host;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::config::{
    ConfigRefusal, Controller, DEBT_MAX_US, FENCE_PERIODS, Field, TICK_US,
};
use kestrike::failover::zone_loop::directory::{
    Color, DirectoryRefusal, DirectoryState, Placement,
};
use kestrike::host::config as owner_config;
use serde_json::json;

use super::{ConfigError, load, target};
use crate::directory::DirectoryError;
use crate::file::FileError;
use crate::fixture::Scratch;
use crate::scratch::own_dir;

/// One edit of a fixture file's JSON.
type Edit<'a> = Box<dyn Fn(&mut serde_json::Value) + 'a>;

fn refusal(scratch: &Scratch, edit: impl FnOnce(&mut serde_json::Value)) -> ConfigError {
    let path = scratch.config(edit);
    load(&path).err().expect("the configuration is refused")
}

/// The refusals that `load` and `target`, the loader of `check`, give for the configuration at `path`.
fn refusals(path: &Path) -> [ConfigError; 2] {
    [
        load(path).err().expect("the configuration is refused"),
        target(path).expect_err("the configuration is refused"),
    ]
}

/// The string the cases below plant in a configuration file.
const MARK: &str = "zq7-marked-by-the-case";
/// The number they plant: above `u16`'s range and inside `u32`'s, so `format`, the owners' `window` and
/// `detach_settle_us` take it as a value and `pages` refuses it.
const NUMBER: u32 = 3_062_911_577;

/// The kinds a parse refusal states for a value that the parser's own text would quote.
const WRONG: &str = "a value of the wrong type";
const RANGE: &str = "a value its field does not take";
const UNKNOWN: &str = "an unknown field";

/// Whether `error` is a parse refusal whose text is `kind`, the one line the fixture writes and a column of
/// `token` in the configuration `scratch` holds, from the token's first character to the one behind its last,
/// and nothing more.
fn names(scratch: &Scratch, error: &ConfigError, kind: &str, token: &str) -> bool {
    let file = fs::read_to_string(scratch.path().join("config.json")).unwrap();
    let first = file.find(token).expect("the file holds the token") + 1;
    let text = error.to_string();
    let column: Option<usize> = text
        .strip_prefix(&format!("configuration file: {kind} at line 1 column "))
        .and_then(|column| column.parse().ok());
    matches!(error, ConfigError::Syntax(_))
        && column.is_some_and(|column| (first..=first + token.len()).contains(&column))
}

/// The fixture names no timer, so each takes its owner default, and no cap, so the census cap is the directory's
/// two shards.
#[test]
fn a_configuration_without_limits_takes_the_owner_defaults_and_the_directory_shard_count() {
    let scratch = Scratch::new("defaults");
    let service = load(&scratch.config(|_| {})).unwrap();
    let config = service.bounds.config();
    assert_eq!(config.tick_us, TICK_US);
    assert_eq!(config.debt_max_us, 3 * config.detach_settle_us);
    assert_eq!(config.population_cap, 2);
    assert_eq!(config.name, "zz-fixture-1a");
    assert_eq!(service.writer.get(), 900);
    assert_eq!(service.state, scratch.path().join("state"));
}

#[test]
fn a_limit_present_in_the_file_replaces_its_default() {
    let scratch = Scratch::new("limits");
    let path = scratch.config(|config| {
        config["population_cap"] = json!(1);
        config["host_hold"] = json!({ "numerator": 1, "denominator": 3 });
        config["loss_ticks"] = json!(3);
        config["debt_max_us"] = json!(600_000_000_u64);
    });
    let service = load(&path).unwrap();
    let config = service.bounds.config();
    assert_eq!(config.debt_max_us, 600_000_000);
    assert_eq!(config.population_cap, 1);
    assert_eq!(
        (config.host_hold.numerator, config.host_hold.denominator),
        (1, 3)
    );
    assert_eq!(config.loss_ticks, 3);
}

#[test]
fn an_absent_debt_bound_is_the_larger_of_its_default_and_three_settle_times() {
    let scratch = Scratch::new("debt-absent");
    for (settle_us, bound_us) in [
        (None, DEBT_MAX_US),
        (Some(DEBT_MAX_US / 3 - 1), DEBT_MAX_US),
        (Some(DEBT_MAX_US / 3 + 1), DEBT_MAX_US + 3),
        (Some(DEBT_MAX_US), 3 * DEBT_MAX_US),
        (Some(u64::MAX / FENCE_PERIODS), u64::MAX),
    ] {
        let path = scratch.config(|config| {
            if let Some(settle_us) = settle_us {
                config["standby_target_us"] = json!(u64::MAX);
                config["detach_settle_us"] = json!(settle_us);
            }
        });
        let service = match load(&path) {
            Ok(service) => service,
            Err(error) => panic!("{settle_us:?}: {error:?}"),
        };
        assert_eq!(
            service.bounds.config().debt_max_us,
            bound_us,
            "{settle_us:?}"
        );
    }
    let past = scratch.config(|config| {
        config["detach_settle_us"] = json!(u64::MAX / FENCE_PERIODS + 1);
    });
    assert!(
        matches!(
            load(&past),
            Err(ConfigError::Zone(ConfigRefusal::FenceBound))
        ),
        "{:?}",
        load(&past).err()
    );
}

#[test]
fn a_debt_bound_the_file_gives_is_validated_as_given() {
    let scratch = Scratch::new("debt-given");
    let given = |bound_us: u64| {
        scratch.config(|config| {
            config["standby_target_us"] = json!(DEBT_MAX_US + 1);
            config["detach_settle_us"] = json!(DEBT_MAX_US);
            config["debt_max_us"] = json!(bound_us);
        })
    };
    let service = load(&given(DEBT_MAX_US + 1)).unwrap();
    assert_eq!(service.bounds.config().debt_max_us, DEBT_MAX_US + 1);
    for (bound_us, refusal) in [
        (
            DEBT_MAX_US,
            "zone configuration refused: DebtMax: `debt_max_us` must be above `detach_settle_us`",
        ),
        (
            DEBT_MAX_US - 1,
            "zone configuration refused: DebtMax: `debt_max_us` must be above `detach_settle_us`",
        ),
        (
            0,
            "zone configuration refused: Zero(DebtMaxUs): `debt_max_us` must be above 0",
        ),
    ] {
        let error = load(&given(bound_us)).err().map(|error| error.to_string());
        assert_eq!(error.as_deref(), Some(refusal), "{bound_us}");
    }
}

#[test]
fn a_file_whose_owner_window_reaches_the_settle_floor_is_refused_and_one_below_it_loads() {
    let scratch = Scratch::new("window-settle");
    let given = |window: u64| {
        scratch.config(|config| {
            config["owner"]["window"] = json!(window);
            config["detach_settle_us"] = json!(306_500_000);
        })
    };
    let service = load(&given(75_758_564)).unwrap();
    assert_eq!(service.bounds.config().owner.window, 75_758_564);
    for window in [193_499_999, 193_500_000] {
        let error = load(&given(window)).err().map(|error| error.to_string());
        assert_eq!(
            error.as_deref(),
            Some(
                "zone configuration refused: WindowFloor: `owner.window` times 1226000 must be below 120000000 \
                 times 774000: lower each owner's window and `owner.window` with it, and keep it above the \
                 larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
                 `owner.clock_error`; where no window holds both, first lower the larger of \
                 `owner.report_deadline` and `owner.report_period`, the deadline where they are equal, and \
                 `owner.clock_error` where the sum still leaves no window, at each owner as well"
            ),
            "{window} us times 1,226,000 is above 120,000,000 times 774,000, which is 92,880,000,000,000"
        );
    }
}

/// One owner's file and its zone's file that state the same six serving bounds, each read by its own program's
/// loader, with a zone settle time of 306.5 s. The last window both programs take is 75,758,564 us: it times
/// 1,226,000 is 92,879,999,464,000, and 120,000,000 times 774,000, the two sides of the least settle time of a
/// detached volume, is 92,880,000,000,000. One microsecond more is 92,880,000,690,000, and both refuse it, so no
/// zone configuration loads whose matching owner's file ends that owner's start.
#[test]
fn a_matching_pair_of_files_loads_in_both_programs_or_in_neither_at_the_owner_s_window_bound() {
    let scratch = Scratch::new("owner-window");
    let user = fs::metadata("/proc/self").unwrap().uid();
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let base = home.join(".tmp/kestrike-reconciler-owner-files");
    prepare_state_dir(&base, user).unwrap();
    let owners = own_dir(&base, "owner-window", 0o700);
    let owner = |window: u64| {
        let path = owners.join(format!("owner-{window}"));
        let text = format!(
            "format=1\nstate=/var/lib/kestrike/owner-1\nkeys=/etc/kestrike/owner-1.keys\nendpoint=7\nport=4000\n\
             client.0=11@10.0.0.11:4100\nput=11\nhugepages=/dev/hugepages\nno_iommu=0\nregistrant_max=8\n\
             retry_max=3\nwindow_us={window}\nreport_deadline_us=100000\nreport_period_us=90000\n\
             clock_error_us=1000\npreempt_deadline_us=200000\nview_us=50000\nlisting_us=1000000\n\
             store_deadline_us=5000\nlisting_deadline_us=6000\nvolume_bytes=1073741824\nkeys_max=1024\n\
             object_bytes=1048576\nattachment=i-0123456789abcdef0\n"
        );
        let mut options = fs::OpenOptions::new();
        let mut file = (options.write(true).create_new(true).mode(0o600))
            .open(&path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
        owner_config::Config::load(&path).map(|_| ())
    };
    let zone = |window: u64| {
        let path = scratch.config(|config| {
            config["detach_settle_us"] = json!(306_500_000);
            config["owner"] = json!({
                "registrant_max": 8,
                "retry_max": 3,
                "window": window,
                "report_deadline": 100_000,
                "report_period": 90_000,
                "clock_error": 1_000,
            });
        });
        load(&path).map(|_| ()).map_err(|error| error.to_string())
    };
    let (below, at) = (75_758_564, 75_758_565);
    let read = [below, at].map(|window| (owner(window), zone(window)));
    fs::remove_dir_all(&owners).unwrap();
    let window = owner_config::Key::Field("window_us");
    let refused = "zone configuration refused: WindowFloor: `owner.window` times 1226000 must be below \
                   120000000 times 774000: lower each owner's window and `owner.window` with it, and keep it above the \
                   larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
                   `owner.clock_error`; where no window holds both, first lower the larger of \
                   `owner.report_deadline` and `owner.report_period`, the deadline where they are equal, and \
                   `owner.clock_error` where the sum still leaves no window, at each owner as well";
    assert_eq!(
        read,
        [
            (Ok(()), Ok(())),
            (
                Err(owner_config::ConfigError::WindowSettle(window)),
                Err(refused.to_owned())
            ),
        ]
    );
}

/// The ways out that `WindowFloor` names, taken from files that no lower window alone mends: the settle floor asks for
/// a window of 75,758,564 us at the most, and each file's two Report times and clock error for one above the sum beside
/// them. A deadline of 40 s counts twice beside a shorter period, so a lower period leaves its sum as it was and a
/// deadline of 30 s, whose sum is 60,001,000 us, loads. A period of 60 s beside a deadline of 20 s counts once: at 30 s
/// it loads. A clock error of 75,758,564 us leaves no window beside any Report times, and one of 1,000 us does.
#[test]
fn a_file_that_leaves_no_window_loads_behind_the_acts_that_the_settle_floor_s_line_names_and_no_other()
 {
    let scratch = Scratch::new("window-way-out");
    let told = |window: u64, (report_deadline, report_period, clock_error): (u64, u64, u64)| {
        let path = scratch.config(|config| {
            config["owner"] = json!({
                "registrant_max": 8,
                "retry_max": 3,
                "window": window,
                "report_deadline": report_deadline,
                "report_period": report_period,
                "clock_error": clock_error,
            });
        });
        load(&path).map(|_| ()).map_err(|error| error.to_string())
    };
    let floor = "zone configuration refused: WindowFloor: `owner.window` times 1226000 must be below 120000000 \
                 times 774000: lower each owner's window and `owner.window` with it, and keep it above the \
                 larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
                 `owner.clock_error`; where no window holds both, first lower the larger of \
                 `owner.report_deadline` and `owner.report_period`, the deadline where they are equal, and \
                 `owner.clock_error` where the sum still leaves no window, at each owner as well";
    let short = "zone configuration refused: Bounds(WindowTooShort): `owner.window` must be above the larger of \
                 `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
                 `owner.clock_error`";
    let most = 75_758_564;
    for (file, sum) in [
        ((40_000_000, 1_000_000, 1_000), 80_001_000),
        ((40_000_000, 500_000, 1_000), 80_001_000),
        ((20_000_000, 60_000_000, 1_000), 80_001_000),
        ((100_000, 90_000, most), 75_958_564),
        ((50_000, 90_000, most), 75_898_564),
    ] {
        assert_eq!(told(sum + 1, file), Err(floor.to_owned()), "{file:?}");
        for window in [sum, most] {
            let read = told(window, file);
            assert_eq!(read, Err(short.to_owned()), "{file:?} at {window} us");
        }
    }
    for file in [
        (30_000_000, 1_000_000, 1_000),
        (20_000_000, 30_000_000, 1_000),
        (100_000, 90_000, 1_000),
    ] {
        assert_eq!(told(most, file), Ok(()), "{file:?}");
    }
}

#[test]
fn an_unknown_configuration_field_is_refused_by_name() {
    let scratch = Scratch::new("unknown-config");
    let error = refusal(&scratch, |config| config["tick_seconds"] = json!(10));
    let ConfigError::Syntax(message) = &error else {
        panic!("{error:?}");
    };
    assert!(
        message.contains("unknown field `tick_seconds`"),
        "{message}"
    );
    let owner = refusal(&scratch, |config| config["owner"]["slack"] = json!(1));
    assert!(
        owner.to_string().contains("unknown field `slack`"),
        "{owner}"
    );
}

/// The file takes no field that names a deploy controller, and the loaded bounds read `Controller::Absent`: the
/// service's loop refuses `ZoneLoop::open_deploy`.
#[test]
fn the_service_s_configuration_names_no_deploy_controller_and_refuses_a_field_for_one() {
    let scratch = Scratch::new("controller");
    let service = load(&scratch.config(|_| {})).unwrap();
    assert_eq!(service.bounds.config().controller, Controller::Absent);
    for value in [json!("Serves"), json!(true)] {
        let error = refusal(&scratch, |config| config["controller"] = value);
        let ConfigError::Syntax(message) = &error else {
            panic!("{error:?}");
        };
        assert!(message.contains("unknown field `controller`"), "{message}");
    }
}

#[test]
fn the_service_s_configuration_holds_no_release_of_the_unfenced_exit_and_refuses_a_field_for_one() {
    let scratch = Scratch::new("unfenced-exit");
    let service = load(&scratch.config(|_| {})).unwrap();
    assert_eq!(service.bounds.config().unfenced_exit, None);
    for value in [json!(true), json!("released"), json!({})] {
        let error = refusal(&scratch, |config| config["unfenced_exit"] = value);
        let ConfigError::Syntax(message) = &error else {
            panic!("{error:?}");
        };
        assert!(
            message.contains("unknown field `unfenced_exit`"),
            "{message}"
        );
    }
}

#[test]
fn an_unknown_directory_field_is_refused_by_its_position() {
    let scratch = Scratch::new("unknown-directory");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| directory["hosts"][0]["role"] = json!("owner"));
    let error = load(&path).err().unwrap();
    let ConfigError::Directory(_, DirectoryError::Syntax(message)) = &error else {
        panic!("{error:?}");
    };
    assert!(
        message.contains("unknown field at line 1 column"),
        "{message}"
    );
    assert!(!message.contains("role"), "{message}");
}

#[test]
fn a_directory_error_quotes_no_text_of_the_file() {
    let scratch = Scratch::new("key-text");
    let path = scratch.config(|_| {});
    let sentinel = "5a".repeat(32);
    let edits: [(&str, Edit<'_>); 6] = [
        (
            "host",
            Box::new(|d| d["hosts"][0]["host"] = json!(sentinel)),
        ),
        (
            "instance",
            Box::new(|d| d["hosts"][0]["instance"] = json!(sentinel)),
        ),
        (
            "state",
            Box::new(|d| d["hosts"][0]["state"] = json!(sentinel)),
        ),
        (
            "report key entry",
            Box::new(|d| d["report_keys"][0] = json!(sentinel)),
        ),
        (
            "field name",
            Box::new(|d| d["hosts"][0][sentinel.as_str()] = json!(1)),
        ),
        ("format", Box::new(|d| d["format"] = json!(sentinel))),
    ];
    for (place, edit) in edits {
        scratch.directory(|directory| edit(directory));
        let error = load(&path).err().unwrap();
        assert!(
            matches!(
                error,
                ConfigError::Directory(_, DirectoryError::Syntax(_) | DirectoryError::Value(_))
            ),
            "{place}: {error:?}"
        );
        assert!(
            !format!("{error} {error:?}").contains(&sentinel),
            "{place}: {error}"
        );
    }
}

#[test]
fn a_directory_reads_each_host_with_its_state_placement_and_report_key() {
    let scratch = Scratch::new("read-back");
    let key = |byte: u8| -> String { (0u8..32).map(|at| format!("{:02x}", at ^ byte)).collect() };
    let path = scratch.directory(|directory| {
        directory["hosts"][1]["state"] = json!("draining");
        directory["hosts"][1]["partition"] = json!(5);
        directory["hosts"][1]["color"] = json!(3);
        directory["hosts"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 2, "state": "retired" }));
        directory["report_keys"] = json!([
            { "host": 13, "key": key(0x30) },
            { "host": 11, "key": key(0x10) },
            { "host": 12, "key": key(0x20) },
        ]);
        directory["request_keys"] = json!([
            { "host": 12, "key": key(0x21) },
            { "host": 13, "key": key(0x31) },
            { "host": 11, "key": key(0x11) },
        ]);
    });
    let directory = crate::directory::read(&path).unwrap();
    let expected = [
        (
            11,
            DirectoryState::Active,
            1,
            0,
            "i-0000000000000000b",
            0x10,
        ),
        (
            12,
            DirectoryState::Draining,
            5,
            3,
            "i-0000000000000000c",
            0x20,
        ),
        (
            13,
            DirectoryState::Retired,
            3,
            2,
            "i-0000000000000000d",
            0x30,
        ),
    ];
    for (host, state, partition, color, instance, byte) in expected {
        let id = Host::new(host).unwrap();
        let entry = directory.host(id).unwrap();
        assert_eq!(entry.state, state, "{host}");
        assert_eq!(
            entry.placement,
            Placement {
                zone: Zone(1),
                partition: Partition(partition),
                color: Color(color),
            },
            "{host}"
        );
        assert_eq!(entry.instance.as_str(), instance, "{host}");
        let bytes: [u8; 32] = std::array::from_fn(|at| at as u8 ^ byte);
        assert_eq!(directory.keys().report(id).unwrap().0, bytes, "{host}");
        let value: [u8; 32] = std::array::from_fn(|at| at as u8 ^ (byte + 1));
        let request = kestrike::failover::planned::PlannedRequest {
            kind: kestrike::failover::planned::Kind::Restart,
            operation: kestrike::failover::report::ExitOperation::new([7; 16]).unwrap(),
            sequence: kestrike::failover::planned::Sequence::of(1, 1),
            shard: kestrike::net::ownership::Shard::new(1).unwrap(),
            generation: kestrike::net::ownership::ShardGeneration::new(1).unwrap(),
            attempts: 1,
            owner: id,
            deadline_us: std::num::NonZeroU32::new(1).unwrap(),
        };
        let key = directory.keys().request(id).unwrap();
        let sealed = kestrike::failover::planned::encode(&request, &key);
        let own = kestrike::failover::planned::RequestKey::of(&value);
        let opened = kestrike::failover::planned::decode(&sealed, id, &own);
        assert_eq!(opened.map(|ok| *ok.request()), Ok(request), "{host}");
    }
}

#[test]
fn a_directory_file_of_format_1_or_without_request_keys_is_refused() {
    let scratch = Scratch::new("request-keys");
    let earlier = scratch.directory(|directory| directory["format"] = json!(1));
    assert!(matches!(
        crate::directory::read(&earlier),
        Err(DirectoryError::Format(1))
    ));
    let bare = scratch.directory(|directory| {
        directory.as_object_mut().unwrap().remove("request_keys");
    });
    assert!(matches!(
        crate::directory::read(&bare),
        Err(DirectoryError::Syntax(_))
    ));
    let short = scratch.directory(|directory| {
        directory["request_keys"].as_array_mut().unwrap().pop();
    });
    assert!(matches!(
        crate::directory::read(&short),
        Err(DirectoryError::Refused(_))
    ));
}

#[test]
fn a_directory_record_written_as_an_array_is_refused() {
    let scratch = Scratch::new("array-records");
    let positional = |record: &serde_json::Value, fields: &[&str]| {
        let named = record.as_object().unwrap();
        assert_eq!(named.len(), fields.len(), "{fields:?}");
        let values = fields.iter().map(|field| named[*field].clone());
        serde_json::Value::Array(values.collect())
    };
    let host = ["host", "instance", "zone", "partition", "color", "state"];
    let lists: [(&str, &[&str]); 4] = [
        ("hosts", &host),
        ("shards", &["shard", "layout"]),
        ("report_keys", &["host", "key"]),
        ("request_keys", &["host", "key"]),
    ];
    for (list, fields) in lists {
        let path = scratch.directory(|directory| {
            let records = directory[list].as_array_mut().unwrap();
            records[0] = positional(&records[0], fields);
        });
        let read = crate::directory::read(&path);
        assert!(
            matches!(read, Err(DirectoryError::Syntax(_))),
            "{list}: {read:?}"
        );
    }
    let path = scratch.directory(|directory| {
        let layout = &mut directory["shards"][0]["layout"];
        *layout = positional(layout, &["units", "slots", "slot_units", "entries"]);
    });
    let read = crate::directory::read(&path);
    assert!(
        matches!(read, Err(DirectoryError::Syntax(_))),
        "layout: {read:?}"
    );
}

/// Each nested record of the configuration is refused when written as an array of its values in field order, as a
/// directory record is, and loads when written as an object. The refusal's place is the record's name: the
/// parser stops at the colon ahead of the array.
#[test]
fn a_configuration_record_written_as_an_array_is_refused() {
    let scratch = Scratch::new("array-config-records");
    let records: [(&str, &[&str]); 2] = [
        (
            "owner",
            &[
                "registrant_max",
                "retry_max",
                "window",
                "report_deadline",
                "report_period",
                "clock_error",
            ],
        ),
        ("host_hold", &["numerator", "denominator"]),
    ];
    let named = |config: &mut serde_json::Value| {
        config["host_hold"] = json!({"numerator": 1, "denominator": 3});
    };
    load(&scratch.config(named)).expect("the records load as objects");
    for (record, fields) in records {
        let error = refusal(&scratch, |config| {
            named(config);
            let object = config[record].as_object().unwrap();
            assert_eq!(object.len(), fields.len(), "{record}");
            let values = fields.iter().map(|field| object[*field].clone());
            config[record] = serde_json::Value::Array(values.collect());
        });
        assert!(
            names(&scratch, &error, WRONG, &format!("\"{record}\":")),
            "{record}: {error:?}"
        );
    }
}

#[test]
fn a_zero_number_or_a_malformed_instance_is_refused_by_its_field() {
    let scratch = Scratch::new("values-directory");
    let path = scratch.config(|_| {});
    let cases: [(&str, Edit<'_>); 4] = [
        ("host 0", Box::new(|d| d["hosts"][0]["host"] = json!(0))),
        ("shard 0", Box::new(|d| d["shards"][0]["shard"] = json!(0))),
        (
            "the instance of host 11",
            Box::new(|d| d["hosts"][0]["instance"] = json!("vol-0a")),
        ),
        (
            "host 0",
            Box::new(|d| d["report_keys"][0]["host"] = json!(0)),
        ),
    ];
    for (named, edit) in cases {
        scratch.directory(|directory| edit(directory));
        let error = load(&path).err().unwrap();
        assert!(
            matches!(&error, ConfigError::Directory(_, DirectoryError::Value(text)) if text == named),
            "{named}: {error:?}"
        );
    }
}

/// NO-FILE-VALUE for the parse and for the format probe ahead of it: a value that the parser refuses reaches no
/// refusal's text, through `load` and through `target`, the loader of `check`. Each refusal reads as the kind
/// of its fault with its line and a column of the refused token: a marked string where a number, a record's
/// field, a record or the `format` stands, and a number that its field does not take.
#[test]
fn a_parse_error_of_the_configuration_prints_no_value_of_the_file() {
    let scratch = Scratch::new("no-value");
    let number = NUMBER.to_string();
    let edits: [(&str, &str, &str, Edit<'_>); 8] = [
        (
            "a string where a number stands",
            WRONG,
            MARK,
            Box::new(|c| c["pages"] = json!(MARK)),
        ),
        (
            "a string where the zone's number stands",
            WRONG,
            MARK,
            Box::new(|c| c["zone"] = json!(MARK)),
        ),
        (
            "a string in a record's field",
            WRONG,
            MARK,
            Box::new(|c| c["owner"]["window"] = json!(MARK)),
        ),
        (
            "a string where a record stands",
            WRONG,
            MARK,
            Box::new(|c| c["owner"] = json!(MARK)),
        ),
        (
            "a string as the format",
            WRONG,
            MARK,
            Box::new(|c| c["format"] = json!(MARK)),
        ),
        (
            "a number above its field's range",
            RANGE,
            &number,
            Box::new(|c| c["pages"] = json!(NUMBER)),
        ),
        (
            "a zone above its field's range",
            RANGE,
            "\"zone\":70000",
            Box::new(|c| c["zone"] = json!(70_000)),
        ),
        (
            "a zero where none is taken",
            RANGE,
            "\"pages\":0",
            Box::new(|c| c["pages"] = json!(0)),
        ),
    ];
    for (place, kind, token, edit) in edits {
        let path = scratch.config(|config| edit(config));
        for error in refusals(&path) {
            assert!(names(&scratch, &error, kind, token), "{place}: {error:?}");
        }
    }
}

/// An unknown field keeps the name the file gives it, at the top and in a record, through `load` and through
/// `target`: a repair goes by that name. A name that holds a control character, or that takes the text past
/// 4,096 bytes, is not printed. Its refusal reads as an unknown field at a column of the name and nothing
/// more, so no name splits the line, forges a line of a tick or outgrows a journal entry. Each file is read
/// by both loaders ahead of the next file's write.
#[test]
fn an_unknown_field_is_named_where_its_name_prints_and_placed_where_it_does_not() {
    let scratch = Scratch::new("unknown-names");
    let forged = format!("x\ntick=1 zone=1 {MARK}");
    let long = "x".repeat(8192);
    type Put = fn(&mut serde_json::Value, &str);
    let places: [(&str, Put); 2] = [
        ("the top", |config, name| config[name] = json!(1)),
        ("a record", |config, name| config["owner"][name] = json!(1)),
    ];
    for (place, put) in places {
        let path = scratch.config(|config| put(config, MARK));
        let named = format!("configuration file: unknown field `{MARK}`, expected one of `");
        for error in refusals(&path) {
            assert!(error.to_string().starts_with(&named), "{place}: {error}");
        }
        for name in [forged.as_str(), "x\u{1b}[2K", long.as_str()] {
            let path = scratch.config(|config| put(config, name));
            let token = serde_json::to_string(name).unwrap();
            for error in refusals(&path) {
                assert!(
                    names(&scratch, &error, UNKNOWN, &token),
                    "{place}: {error:?}"
                );
            }
        }
    }
}

/// A file that holds one bare value fails the format probe, which reads it ahead of the parse. The place is
/// the end of that value: the closing quote of the string, two columns behind the mark's length, and the
/// tenth digit of the number.
#[test]
fn a_file_that_is_no_object_is_refused_at_the_format_probe_by_its_kind_and_the_end_of_its_value() {
    let scratch = Scratch::new("no-value-bare");
    let path = scratch.config(|_| {});
    let files = [
        ("a bare string", format!("\"{MARK}\""), MARK.len() + 2),
        ("a bare number", NUMBER.to_string(), 10),
    ];
    for (place, file, column) in files {
        scratch.write("config.json", &file);
        let line = format!("configuration file: {WRONG} at line 1 column {column}");
        for error in refusals(&path) {
            assert_eq!(error.to_string(), line, "{place}");
        }
    }
}

/// NO-FILE-VALUE for three refusals whose refused fields hold the planted number: a `format` of that number, a
/// window too short, where the owners' window and report deadline hold it, and a window that reaches the
/// settle floor, where the owners' window and `detach_settle_us` hold it. The format's line is the fixed
/// sentence `configuration file: a format other than 2`, from `load` and from `target`, and holds no number of
/// the file. Each window's line is the name of its check and the requirement of that check by the fields'
/// names. The line of the short window holds neither the planted number nor the bound summed from it, twice
/// that number plus the fixture's clock error of 5. The line of the settle floor holds the build's own
/// 1226000, 120000000 and 774000, and not the planted number.
///
/// Each row matches the typed error ahead of its text, so a loader that keeps the lines and loses the
/// variant's values fails. `Format` holds the planted number. The windows' values are written out by hand:
/// `WindowTooShort` holds the planted window, 3,062,911,577, and the bound 6,125,823,159, which is
/// 3,062,911,577 + 3,062,911,577 + 5: the planted deadline, the larger beside the fixture's report period of
/// 20, plus that deadline, plus the fixture's clock error. `WindowFloor` holds no value.
#[test]
fn a_refused_format_and_a_refused_window_print_no_number_of_the_file() {
    let scratch = Scratch::new("no-value-numbers");
    let number = u64::from(NUMBER);
    type Typed = fn(&ConfigError) -> bool;
    let rows: [(&str, Typed, &[u64], Edit<'_>); 3] = [
        (
            "configuration file: a format other than 2",
            |error| matches!(error, ConfigError::Format(NUMBER)),
            &[number],
            Box::new(|c| c["format"] = json!(number)),
        ),
        (
            "zone configuration refused: Bounds(WindowTooShort): `owner.window` must be above the larger of \
             `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
             `owner.clock_error`",
            |error| {
                matches!(
                    error,
                    ConfigError::Zone(ConfigRefusal::Bounds(BoundsError::WindowTooShort {
                        window: 3_062_911_577,
                        needed_above: 6_125_823_159,
                    }))
                )
            },
            &[number, 2 * number + 5],
            Box::new(|c| {
                c["owner"]["window"] = json!(number);
                c["owner"]["report_deadline"] = json!(number);
            }),
        ),
        (
            "zone configuration refused: WindowFloor: `owner.window` times 1226000 must be below 120000000 \
             times 774000: lower each owner's window and `owner.window` with it, and keep it above the \
             larger of `owner.report_period` and `owner.report_deadline`, plus `owner.report_deadline` plus \
             `owner.clock_error`; where no window holds both, first lower the larger of `owner.report_deadline` \
             and `owner.report_period`, the deadline where they are equal, and `owner.clock_error` where the sum \
             still leaves no window, at each owner as well",
            |error| matches!(error, ConfigError::Zone(ConfigRefusal::WindowFloor)),
            &[number],
            Box::new(|c| {
                c["owner"]["window"] = json!(number);
                c["detach_settle_us"] = json!(number);
            }),
        ),
    ];
    for (line, typed, planted, edit) in rows {
        let error = refusal(&scratch, |config| edit(config));
        assert!(typed(&error), "{line}: {error:?}");
        let text = error.to_string();
        for number in planted {
            assert!(
                !text.contains(&number.to_string()),
                "{line}: the refusal's text holds {number}"
            );
        }
        assert_eq!(text, line);
    }
    let path = scratch.config(|config| config["format"] = json!(number));
    let targeted = target(&path).expect_err("the configuration is refused");
    assert_eq!(
        targeted.to_string(),
        "configuration file: a format other than 2"
    );
}

#[test]
fn a_null_optional_limit_is_refused() {
    let scratch = Scratch::new("null-limit");
    for field in ["population_cap", "host_hold", "tick_us"] {
        let error = refusal(&scratch, |config| config[field] = serde_json::Value::Null);
        assert!(
            names(&scratch, &error, WRONG, &format!("\"{field}\":null")),
            "{field}: {error:?}"
        );
    }
}

/// Two values fail: a zero tick and a loss count of one. Validation reports the zero, the earlier check.
#[test]
fn the_first_failed_zone_check_is_the_one_named() {
    let scratch = Scratch::new("first-check");
    let error = refusal(&scratch, |config| {
        config["tick_us"] = json!(0);
        config["loss_ticks"] = json!(1);
    });
    assert!(
        matches!(error, ConfigError::Zone(ConfigRefusal::Zero(Field::TickUs))),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "zone configuration refused: Zero(TickUs): `tick_us` must be above 0"
    );
    let floor = refusal(&scratch, |config| config["tick_us"] = json!(10));
    assert_eq!(
        floor.to_string(),
        "zone configuration refused: TickFloor: `tick_us` must be at least 1000"
    );
    let loss = refusal(&scratch, |config| config["loss_ticks"] = json!(1));
    assert!(
        matches!(loss, ConfigError::Zone(ConfigRefusal::LossTicks)),
        "{loss:?}"
    );
    let debt = refusal(&scratch, |config| {
        config["debt_max_us"] = json!(300_000_000_u64);
    });
    assert!(
        matches!(debt, ConfigError::Zone(ConfigRefusal::DebtMax)),
        "{debt:?}"
    );
}

#[test]
fn service_values_outside_their_types_are_refused_by_field() {
    let scratch = Scratch::new("values");
    for (field, value) in [
        ("region", json!("US_EAST_1")),
        ("table", json!("t")),
        ("state", json!("relative/state")),
        ("state", json!("/var/lib/kestrike\nreconciler")),
        ("state", json!("/var/lib/kestrike\u{1b}[2K")),
        ("writer", json!(0)),
        (
            "directory",
            json!("/etc/kestrike\nreconciler/directory.json"),
        ),
        ("directory", json!("/etc/kestrike\u{1b}[2K/directory.json")),
        ("status_key", json!("/etc/kestrike\nreconciler/status.key")),
        ("status_key", json!("/etc/kestrike\u{1b}[2K/status.key")),
    ] {
        let split = value
            .as_str()
            .is_some_and(|path| path.contains(char::is_control));
        let path = scratch.config(|config| config[field] = value);
        let error = load(&path).err().expect("the configuration is refused");
        assert!(
            matches!(error, ConfigError::Value(named) if named == field),
            "{field}: {error:?}"
        );
        if split && matches!(field, "state" | "directory") {
            let targeted = target(&path).expect_err("the configuration is refused");
            let named = matches!(targeted, ConfigError::Value(named) if named == field);
            assert!(named, "{field}: {targeted:?}");
        }
    }
    let name = refusal(&scratch, |config| config["name"] = json!("eu-west-1a"));
    assert!(matches!(name, ConfigError::Value("name")), "{name:?}");
}

#[test]
fn a_file_of_another_format_is_refused_by_its_format() {
    let scratch = Scratch::new("format");
    let format = refusal(&scratch, |config| {
        config["format"] = json!(1);
        config["replacement"] = json!({"units": 64, "slots": 3, "slot_units": 3, "entries": 64});
    });
    assert!(matches!(format, ConfigError::Format(1)), "{format:?}");
    let stated = refusal(&scratch, |config| {
        config["replacement"] = json!({"units": 64, "slots": 3, "slot_units": 3, "entries": 64});
    });
    let named = "configuration file: unknown field `replacement`";
    assert!(stated.to_string().starts_with(named), "{stated}");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| {
        directory["format"] = json!(4);
        directory["hosts"][0]["role"] = json!("owner");
    });
    let error = load(&path).err().unwrap();
    assert!(
        matches!(error, ConfigError::Directory(_, DirectoryError::Format(4))),
        "{error:?}"
    );
}

#[test]
fn a_configuration_others_may_write_is_refused() {
    let scratch = Scratch::new("writable");
    let path = scratch.config(|_| {});
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::File(FileError::Writable)
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(load(&path).is_ok());
}

#[test]
fn a_directory_readable_by_others_is_refused() {
    let scratch = Scratch::new("shared-directory");
    let path = scratch.config(|_| {});
    let directory = scratch.path().join("directory.json");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o644)).unwrap();
    let error = load(&path).err().unwrap();
    assert!(
        matches!(
            error,
            ConfigError::Directory(_, DirectoryError::File(FileError::Shared))
        ),
        "{error:?}"
    );
}

#[test]
fn a_directory_refusal_names_the_listing_check() {
    let scratch = Scratch::new("refused-directory");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| directory["hosts"][1]["host"] = json!(11));
    let error = load(&path).err().unwrap();
    assert!(
        matches!(
            error,
            ConfigError::Directory(_, DirectoryError::Refused(DirectoryRefusal::DuplicateHost(host)))
                if host.get() == 11
        ),
        "{error:?}"
    );
    scratch.directory(|directory| directory["report_keys"][1]["key"] = json!("12"));
    let error = load(&path).err().unwrap();
    assert!(
        matches!(error, ConfigError::Directory(_, DirectoryError::Value(_))),
        "{error:?}"
    );
}

#[test]
fn a_directory_of_another_zone_is_refused() {
    let scratch = Scratch::new("zone");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| directory["zone"] = json!(2));
    let error = load(&path).err().unwrap();
    assert!(
        matches!(error, ConfigError::DirectoryZone { config, directory, .. } if config.0 == 1 && directory.0 == 2),
        "{error:?}"
    );
}

#[test]
fn a_status_key_other_than_64_hexadecimal_digits_is_refused() {
    let scratch = Scratch::new("status-key");
    let path = scratch.config(|_| {});
    scratch.write("status.key", "abcd\n");
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKeyDigits(_)
    ));
    scratch.write("status.key", &"A".repeat(64));
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKeyDigits(_)
    ));
    scratch.write("status.key", &format!("{}\n\n", "a".repeat(64)));
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKey(_, FileError::TooLarge(65))
    ));
    scratch.write("status.key", &"a".repeat(64));
    assert!(load(&path).is_ok());
    let key = scratch.path().join("status.key");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKey(_, FileError::Shared)
    ));
}

/// The load's order, by the one check each load names: the configuration's own values, the directory file, the
/// zone's values, the status key file, then the fit of the zone's name to the region. The case adds the faults
/// from the last check toward the first, so each line shows its check ahead of every check an earlier line of
/// this case names. The load holds
/// the directory file to no directory admitted before it: a file relisted at one `version`, which a running loop
/// refuses by succession, passes, and the load still names the status key file. Each mode is set through a handle
/// on the file the fixture wrote, opened through no link.
#[test]
fn a_load_names_the_first_failed_check_in_the_order_of_its_files() {
    let scratch = Scratch::new("order");
    let widen = |name: &str, mode: u32| {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(scratch.path().join(name))
            .unwrap();
        file.set_permissions(fs::Permissions::from_mode(mode))
            .unwrap();
    };
    let shared =
        "a key file must belong to this process's user and grant no group or other permission";
    let named = |path: &std::path::Path| load(path).err().unwrap().to_string();
    let file = |name: &str| scratch.path().join(name).display().to_string();
    let path = scratch.config(|config| config["name"] = json!("eu-west-1a"));
    assert_eq!(named(&path), "configuration field \"name\": invalid value");
    widen("status.key", 0o640);
    let key_shared = format!("status key file: {}: {shared}", file("status.key"));
    assert_eq!(named(&path), key_shared);
    scratch.directory(|directory| directory["zone_hold"] = json!(true));
    assert_eq!(named(&path), key_shared);
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
    });
    widen("status.key", 0o640);
    assert_eq!(
        named(&path),
        "zone configuration refused: Zero(TickUs): `tick_us` must be above 0"
    );
    widen("directory.json", 0o640);
    assert_eq!(
        named(&path),
        format!("directory file: {}: {shared}", file("directory.json"))
    );
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
        config["table"] = json!("x");
    });
    widen("status.key", 0o640);
    widen("directory.json", 0o640);
    assert_eq!(named(&path), "configuration field \"table\": invalid value");
}

#[test]
fn the_times_line_states_each_time_under_its_own_name_in_microseconds_and_in_seconds() {
    let scratch = Scratch::new("times-each");
    let path = scratch.config(|config| {
        config["report_period_us"] = json!(3_012_000);
        config["tick_us"] = json!(7_000);
        config["stopped_dwell_us"] = json!(310);
        config["impaired_dwell_us"] = json!(190);
        config["attach_settle_us"] = json!(31);
        config["attach_stuck_us"] = json!(910);
        config["detach_settle_us"] = json!(320_000_000);
        config["debt_max_us"] = json!(1_000_000_000);
        config["enroll_stuck_us"] = json!(63_330_000);
        config["create_settle_us"] = json!(340);
        config["standby_target_us"] = json!(330_000_000);
        config["create_backoff_us"] = json!(61);
        config["create_backoff_max_us"] = json!(620);
        config["attach_window_us"] = json!(63_000);
        config["enroll_inflight_max"] = json!(3);
        config["attach_starts_per_window"] = json!(7);
    });
    assert_eq!(
        load(&path).unwrap().times(),
        "times in force, in microseconds and in seconds: report_period_us=3012000 (3.012 s), \
         tick_us=7000 (0.007 s), stopped_dwell_us=310 (0.00031 s), impaired_dwell_us=190 (0.00019 s), \
         attach_settle_us=31 (0.000031 s), attach_stuck_us=910 (0.00091 s), detach_settle_us=320000000 (320 s), \
         debt_max_us=1000000000 (1000 s), enroll_stuck_us=63330000 (63.33 s), create_settle_us=340 (0.00034 s), \
         standby_target_us=330000000 (330 s), create_backoff_us=61 (0.000061 s), \
         create_backoff_max_us=620 (0.00062 s), attach_window_us=63000 (0.063 s); windows: \
         fresh=9036000 (9.036 s), silent=18072000 (18.072 s), fence=960000000 (960 s); limits: enroll_inflight_max=3, \
         attach_starts_per_window=7, serves=2 of 2 shards inside standby_target_us; owner, in the owners' unit: \
         window=36, report_deadline=10, report_period=20, clock_error=5"
    );
    // One start a window and a window as long as the target: the window admits one start inside the target,
    // of the fixture directory's two shards. Seven starts in each of 5,239 windows admit more than both.
    let narrow = scratch.config(|config| {
        config["standby_target_us"] = json!(600_000_000);
        config["attach_window_us"] = json!(600_000_000);
        config["attach_starts_per_window"] = json!(1);
    });
    let limits = |times: String| {
        let from = times.find("serves=").unwrap();
        let to = times.find("; owner").unwrap();
        times[from..to].to_owned()
    };
    let narrow = load(&narrow).unwrap();
    assert_eq!(
        limits(narrow.times()),
        "serves=1 of 2 shards inside standby_target_us"
    );
    std::fs::remove_file(scratch.path().join("directory.json")).unwrap();
    assert_eq!(
        limits(narrow.times()),
        "serves=1 of 2 shards inside standby_target_us",
        "the count of the directory the service loaded, with no second read of the file"
    );
    assert_eq!(super::seconds(0), "0 s");
    assert_eq!(super::seconds(u64::MAX), "18446744073709.551615 s");
}

/// The tick floor is 1,000 microseconds: a `tick_us` one below it is refused, and the floor itself loads.
#[test]
fn a_tick_of_999_microseconds_is_refused_and_one_of_1000_loads() {
    let scratch = Scratch::new("tick-floor");
    let loaded = |tick_us: u64| {
        let path = scratch.config(|config| config["tick_us"] = json!(tick_us));
        load(&path)
            .map(|service| service.bounds.config().tick_us)
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        loaded(999),
        Err("zone configuration refused: TickFloor: `tick_us` must be at least 1000".to_owned())
    );
    assert_eq!(loaded(1_000), Ok(1_000));
}
