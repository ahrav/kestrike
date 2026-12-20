use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use kestrike::failover::arbiter::Partition;
use kestrike::failover::records::Host;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::config::{
    ConfigRefusal, Controller, DEBT_MAX_US, FENCE_PERIODS, Field, TICK_US,
};
use kestrike::failover::zone_loop::directory::{
    Color, DirectoryRefusal, DirectoryState, Placement,
};
use serde_json::json;

use super::{ConfigError, load};
use crate::directory::DirectoryError;
use crate::file::FileError;
use crate::fixture::Scratch;

/// One edit of a fixture file's JSON.
type Edit<'a> = Box<dyn Fn(&mut serde_json::Value) + 'a>;

fn refusal(scratch: &Scratch, edit: impl FnOnce(&mut serde_json::Value)) -> ConfigError {
    let path = scratch.config(edit);
    load(&path).err().expect("the configuration is refused")
}

/// What a parse refusal of a value prints ahead of its column, on the one line the fixture writes.
const DATA: &str = "configuration file: a value of the wrong type, an unknown variant or an unknown field at line 1 \
                    column ";

/// Whether `error` is a parse refusal that names its kind and a column of `token` in the configuration `scratch`
/// holds, from the token's first character to the one behind its last.
fn names(scratch: &Scratch, error: &ConfigError, token: &str) -> bool {
    let file = fs::read_to_string(scratch.path().join("config.json")).unwrap();
    let first = file.find(token).expect("the file holds the token") + 1;
    let text = error.to_string();
    let column: Option<usize> = text
        .strip_prefix(DATA)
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
    assert_eq!(config.name, "us-east-1a");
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
            config["detach_settle_us"] = json!(DEBT_MAX_US);
            config["debt_max_us"] = json!(bound_us);
        })
    };
    let service = load(&given(DEBT_MAX_US + 1)).unwrap();
    assert_eq!(service.bounds.config().debt_max_us, DEBT_MAX_US + 1);
    for (bound_us, refusal) in [
        (DEBT_MAX_US, "zone configuration refused: DebtMax"),
        (DEBT_MAX_US - 1, "zone configuration refused: DebtMax"),
        (0, "zone configuration refused: Zero(DebtMaxUs)"),
    ] {
        let error = load(&given(bound_us)).err().map(|error| error.to_string());
        assert_eq!(error.as_deref(), Some(refusal), "{bound_us}");
    }
}

/// An unknown field's name is text of the file, so the refusal names the field's place and not its name.
#[test]
fn an_unknown_configuration_field_is_refused_by_its_position() {
    let scratch = Scratch::new("unknown-config");
    let error = refusal(&scratch, |config| config["tick_seconds"] = json!(10));
    assert!(names(&scratch, &error, "\"tick_seconds\""), "{error:?}");
    assert!(!error.to_string().contains("tick_seconds"), "{error}");
    let owner = refusal(&scratch, |config| config["owner"]["slack"] = json!(1));
    assert!(names(&scratch, &owner, "\"slack\""), "{owner:?}");
    assert!(!owner.to_string().contains("slack"), "{owner}");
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
        assert!(names(&scratch, &error, "\"controller\""), "{error:?}");
    }
}

#[test]
fn an_unknown_directory_field_is_refused_by_its_position() {
    let scratch = Scratch::new("unknown-directory");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| directory["hosts"][0]["role"] = json!("owner"));
    let error = load(&path).err().unwrap();
    let ConfigError::Directory(DirectoryError::Syntax(message)) = &error else {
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
                ConfigError::Directory(DirectoryError::Syntax(_) | DirectoryError::Value(_))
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
/// directory record is, and loads when written as an object.
#[test]
fn a_configuration_record_written_as_an_array_is_refused() {
    let scratch = Scratch::new("array-config-records");
    let records: [(&str, &[&str]); 3] = [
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
        ("replacement", &["units", "slots", "slot_units", "entries"]),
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
            names(&scratch, &error, &format!("\"{record}\":[")),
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
            matches!(&error, ConfigError::Directory(DirectoryError::Value(text)) if text == named),
            "{named}: {error:?}"
        );
    }
}

#[test]
fn a_null_optional_limit_is_refused() {
    let scratch = Scratch::new("null-limit");
    for field in ["population_cap", "host_hold", "tick_us"] {
        let error = refusal(&scratch, |config| config[field] = serde_json::Value::Null);
        assert!(
            names(&scratch, &error, &format!("\"{field}\":null")),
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
        "zone configuration refused: Zero(TickUs)"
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
        ("writer", json!(0)),
    ] {
        let error = refusal(&scratch, |config| config[field] = value);
        assert!(
            matches!(error, ConfigError::Value(named) if named == field),
            "{field}: {error:?}"
        );
    }
    let name = refusal(&scratch, |config| config["name"] = json!("eu-west-1a"));
    assert!(matches!(name, ConfigError::Value("name")), "{name:?}");
}

/// A file of a later format reports its format, ahead of the fields the earlier shape does not know.
#[test]
fn a_file_of_another_format_is_refused_by_its_format() {
    let scratch = Scratch::new("format");
    let format = refusal(&scratch, |config| {
        config["format"] = json!(2);
        config["tick_seconds"] = json!(10);
    });
    assert!(matches!(format, ConfigError::Format(2)), "{format:?}");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| {
        directory["format"] = json!(3);
        directory["hosts"][0]["role"] = json!("owner");
    });
    let error = load(&path).err().unwrap();
    assert!(
        matches!(error, ConfigError::Directory(DirectoryError::Format(3))),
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
            ConfigError::Directory(DirectoryError::File(FileError::Shared))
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
            ConfigError::Directory(DirectoryError::Refused(DirectoryRefusal::DuplicateHost(host)))
                if host.get() == 11
        ),
        "{error:?}"
    );
    scratch.directory(|directory| directory["report_keys"][1]["key"] = json!("12"));
    let error = load(&path).err().unwrap();
    assert!(
        matches!(error, ConfigError::Directory(DirectoryError::Value(_))),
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
        matches!(error, ConfigError::DirectoryZone { config, directory } if config.0 == 1 && directory.0 == 2),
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
        ConfigError::StatusKeyDigits
    ));
    scratch.write("status.key", &"A".repeat(64));
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKeyDigits
    ));
    scratch.write("status.key", &format!("{}\n\n", "a".repeat(64)));
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKey(FileError::TooLarge(65))
    ));
    scratch.write("status.key", &"a".repeat(64));
    assert!(load(&path).is_ok());
    let key = scratch.path().join("status.key");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(matches!(
        load(&path).err().unwrap(),
        ConfigError::StatusKey(FileError::Shared)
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
    let path = scratch.config(|config| config["name"] = json!("eu-west-1a"));
    assert_eq!(named(&path), "configuration field \"name\": invalid value");
    widen("status.key", 0o640);
    assert_eq!(named(&path), format!("status key file: {shared}"));
    scratch.directory(|directory| directory["zone_hold"] = json!(true));
    assert_eq!(named(&path), format!("status key file: {shared}"));
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
    });
    widen("status.key", 0o640);
    assert_eq!(named(&path), "zone configuration refused: Zero(TickUs)");
    widen("directory.json", 0o640);
    assert_eq!(named(&path), format!("directory file: {shared}"));
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
        config["table"] = json!("x");
    });
    widen("status.key", 0o640);
    widen("directory.json", 0o640);
    assert_eq!(named(&path), "configuration field \"table\": invalid value");
}

/// The loaded replacement layout is the file's, field by field: a layout whose four fields differ from each other
/// and from the fixture's loads with each value in its own field.
#[test]
fn the_loaded_replacement_layout_is_the_one_the_file_states_field_by_field() {
    let scratch = Scratch::new("replacement");
    let stated = json!({ "units": 128, "slots": 5, "slot_units": 4, "entries": 96 });
    let path = scratch.config(|config| config["replacement"] = stated.clone());
    let layout = load(&path).unwrap().bounds.config().replacement;
    let (units, slots) = (layout.units, layout.slots);
    let (slot_units, entries) = (layout.slot_units, layout.entries);
    let loaded = json!({
        "units": units,
        "slots": slots,
        "slot_units": slot_units,
        "entries": entries,
    });
    assert_eq!(loaded, stated);
}

/// The string the cases below plant in a configuration file.
const MARK: &str = "zq7-marked-by-the-case";
/// The number they plant: above `u16`'s range and inside `u32`'s, so `format`, a layout's `slot_units` and the
/// owners' `window` take it as a value and `pages` refuses it.
const NUMBER: u32 = 3_062_911_577;

/// NO-FILE-VALUE for the parse and for the format probe ahead of it: a planted string or number that the parser
/// refuses reaches no refusal's text, as a value of the wrong type, as a record's place, as an unknown field's
/// name or as a number out of its range. The text names the fault's kind and, on the file's one line, a column
/// from the planted value's first character to the one behind its last.
#[test]
fn a_refused_parse_names_its_place_and_kind_and_no_value_of_the_file() {
    let scratch = Scratch::new("no-value-parse");
    let number = NUMBER.to_string();
    let edits: [(&str, &str, Edit<'_>); 6] = [
        (
            "a string where a number stands",
            MARK,
            Box::new(|c| c["pages"] = json!(MARK)),
        ),
        (
            "a string in a record's field",
            MARK,
            Box::new(|c| c["owner"]["window"] = json!(MARK)),
        ),
        (
            "a string where a record stands",
            MARK,
            Box::new(|c| c["replacement"] = json!(MARK)),
        ),
        (
            "the name of an unknown field",
            MARK,
            Box::new(|c| c[MARK] = json!(1)),
        ),
        (
            "a string as the format",
            MARK,
            Box::new(|c| c["format"] = json!(MARK)),
        ),
        (
            "a number above its field's range",
            &number,
            Box::new(|c| c["pages"] = json!(NUMBER)),
        ),
    ];
    for (place, planted, edit) in edits {
        let error = refusal(&scratch, |config| edit(config));
        assert!(
            !error.to_string().contains(planted),
            "{place}: the refusal's text holds the planted value"
        );
        assert!(
            names(&scratch, &error, planted),
            "{place}: the refusal's text does not name the kind and a column of the planted value"
        );
    }
}

/// A file that holds one bare value fails the format probe, which reads it ahead of the parse. The place is the
/// end of that value: the closing quote of the string, two columns behind the mark's length, and the tenth digit
/// of the number.
#[test]
fn a_file_that_is_no_object_is_refused_at_the_format_probe_by_its_place_and_kind() {
    let scratch = Scratch::new("no-value-bare");
    let path = scratch.config(|_| {});
    let files = [
        ("a bare string", format!("\"{MARK}\""), MARK.len() + 2),
        ("a bare number", NUMBER.to_string(), 10),
    ];
    for (place, file, column) in files {
        scratch.write("config.json", &file);
        let error = load(&path).err().expect("the file is refused");
        assert!(
            error.to_string() == format!("{DATA}{column}"),
            "{place}: the refusal's text is not its kind at column {column}"
        );
    }
}

/// NO-FILE-VALUE for the refusals that carried a number of the file: another `format`, and each zone refusal
/// whose variant holds the owners' window or a field of the replacement layout. Each line is the names of the
/// refusal's variants, as `failover::bounds` and `failover::records` spell them, and holds no digit of the
/// number planted in the refused field. Too few slots is a count below three, so its planted number is 2. The
/// layout's slots are three units each, so its prefix floor is 9 units and three for each slot: 6,000,000,009
/// for two thousand million slots, above the planted prefix, and for 1,020,970,523 slots the planted number
/// and one, a prefix the slots take whole. The widest prefix a volume holds is below 2^37 units, and the last
/// planted prefix is above it.
#[test]
fn a_refused_format_and_a_refused_zone_value_print_no_number_of_the_file() {
    let scratch = Scratch::new("no-value-kinds");
    let number = u64::from(NUMBER);
    let wide: u64 = 306_291_157_799;
    let cases: [(&str, u64, Edit<'_>); 7] = [
        (
            "configuration file: a format other than 1",
            number,
            Box::new(|c| c["format"] = json!(number)),
        ),
        (
            "zone configuration refused: Bounds(WindowTooShort)",
            number,
            Box::new(|c| {
                c["owner"]["window"] = json!(number);
                c["owner"]["report_deadline"] = json!(number);
            }),
        ),
        (
            "zone configuration refused: Layout(TooFewSlots)",
            2,
            Box::new(|c| c["replacement"]["slots"] = json!(2)),
        ),
        (
            "zone configuration refused: Layout(SlotUnits)",
            number,
            Box::new(|c| c["replacement"]["slot_units"] = json!(number)),
        ),
        (
            "zone configuration refused: Layout(BelowFloor)",
            number,
            Box::new(|c| {
                c["replacement"]["slots"] = json!(2_000_000_000_u32);
                c["replacement"]["units"] = json!(number);
            }),
        ),
        (
            "zone configuration refused: Layout(NoDeltaBlock)",
            number + 1,
            Box::new(|c| {
                c["replacement"]["slots"] = json!(1_020_970_523_u32);
                c["replacement"]["units"] = json!(number + 1);
            }),
        ),
        (
            "zone configuration refused: Layout(TooWide)",
            wide,
            Box::new(|c| c["replacement"]["units"] = json!(wide)),
        ),
    ];
    for (named, planted, edit) in cases {
        let text = refusal(&scratch, |config| edit(config)).to_string();
        assert!(
            !text.contains(&planted.to_string()),
            "{named}: the refusal's text holds the planted number"
        );
        assert!(text == named, "the refusal's text is not {named:?}");
    }
}
