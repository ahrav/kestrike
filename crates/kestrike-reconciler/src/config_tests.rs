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
            Err(ConfigError::Zone(ConfigRefusal::FenceBound, _))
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
        (
            DEBT_MAX_US,
            "zone configuration refused: DebtMax: debt_max_us 900000000 is not above detach_settle_us 900000000",
        ),
        (
            DEBT_MAX_US - 1,
            "zone configuration refused: DebtMax: debt_max_us 899999999 is not above detach_settle_us 900000000",
        ),
        (
            0,
            "zone configuration refused: Zero(DebtMaxUs): debt_max_us is 0",
        ),
    ] {
        let error = load(&given(bound_us)).err().map(|error| error.to_string());
        assert_eq!(error.as_deref(), Some(refusal), "{bound_us}");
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

/// The position counts in the directory file, and the line opens with the configuration's path: the line ends
/// on the member of the configuration that names the directory file and the path it holds.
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
    let named = format!(
        "; `directory` names {}",
        scratch.path().join("directory.json").display()
    );
    assert!(error.to_string().ends_with(&named), "{error}");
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
            matches!(&error, ConfigError::Syntax(message) if message.contains("expected a JSON object")),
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

#[test]
fn a_null_optional_limit_is_refused() {
    let scratch = Scratch::new("null-limit");
    for field in ["population_cap", "host_hold", "tick_us"] {
        let error = refusal(&scratch, |config| config[field] = serde_json::Value::Null);
        assert!(
            matches!(&error, ConfigError::Syntax(message) if message.contains("invalid type: null")),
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
        matches!(
            error,
            ConfigError::Zone(ConfigRefusal::Zero(Field::TickUs), _)
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "zone configuration refused: Zero(TickUs): tick_us is 0"
    );
    let loss = refusal(&scratch, |config| config["loss_ticks"] = json!(1));
    assert!(
        matches!(loss, ConfigError::Zone(ConfigRefusal::LossTicks, _)),
        "{loss:?}"
    );
    let debt = refusal(&scratch, |config| {
        config["debt_max_us"] = json!(300_000_000_u64);
    });
    assert!(
        matches!(debt, ConfigError::Zone(ConfigRefusal::DebtMax, _)),
        "{debt:?}"
    );
}

/// Each refused value of the service's own names its field and, behind the words every such line opens with,
/// what the loader accepts there. A zone name is judged against the region, so its line names `region` as well:
/// a region written as a zone's name is refused at `name`, and that line is the one place that says so.
#[test]
fn service_values_outside_their_types_are_refused_by_field() {
    let scratch = Scratch::new("values");
    let region = "an AWS region name of 1 to 32 lowercase ASCII letters, digits and hyphens, such as us-east-1";
    let zone = "the value of `region`, a region name that ends in a digit, and behind it a zone's suffix, as \
                us-east-1a behind us-east-1";
    for (field, value, accepted) in [
        ("region", json!("US_EAST_1"), region),
        (
            "table",
            json!("t"),
            "a DynamoDB table name of 3 to 255 ASCII letters, digits, `_`, `-` and `.`",
        ),
        ("state", json!("relative/state"), "an absolute path"),
        ("writer", json!(0), "a host number above 0"),
        ("name", json!("eu-west-1a"), zone),
    ] {
        let error = refusal(&scratch, |config| config[field] = value);
        assert!(
            matches!(error, ConfigError::Value(named, _) if named == field),
            "{field}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!("configuration field {field:?}: invalid value: expected {accepted}"),
        );
    }
    let misplaced = refusal(&scratch, |config| config["region"] = json!("us-east-1a"));
    assert_eq!(
        misplaced.to_string(),
        format!("configuration field \"name\": invalid value: expected {zone}"),
    );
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
        matches!(error, ConfigError::Directory(_, DirectoryError::Format(3))),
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

/// A refused listing prints its check's name and, behind it, the members of the file and the host or shard number
/// the check found: the lines are written by hand from the rule each `DirectoryRefusal` states. A count at a
/// bound loads, and the count behind it is refused.
#[test]
fn a_directory_refusal_names_the_listing_check() {
    let scratch = Scratch::new("refused-directory");
    let path = scratch.config(|_| {});
    let key = |digits: &str| json!(digits.repeat(32));
    let shards = |count: u32| {
        let layout = json!({ "units": 64, "slots": 3, "slot_units": 3, "entries": 64 });
        let listed = (1..=count).map(|shard| json!({ "shard": shard, "layout": layout }));
        serde_json::Value::Array(listed.collect())
    };
    let pair = "`report_keys` or `request_keys`";
    let refused: [(Edit<'_>, String); 11] = [
        (
            Box::new(|d| d["host_roles_max"] = json!(0)),
            "RolesMax: host_roles_max is 0 or above 128".into(),
        ),
        (
            Box::new(|d| d["host_roles_max"] = json!(129)),
            "RolesMax: host_roles_max is 0 or above 128".into(),
        ),
        (
            Box::new(|d| d["hosts"][1]["host"] = json!(11)),
            "DuplicateHost(Host(11)): `hosts` lists host 11 twice".into(),
        ),
        (
            Box::new(|d| d["hosts"][1]["instance"] = d["hosts"][0]["instance"].clone()),
            "DuplicateInstance(Host(12)): the instance of host 12 is the instance of another entry of `hosts` too"
                .into(),
        ),
        (
            Box::new(|d| d["shards"][1]["shard"] = json!(1)),
            "DuplicateShard(Shard(1)): `shards` lists shard 1 twice".into(),
        ),
        (
            Box::new(|d| d["shards"][1]["layout"]["slot_units"] = json!(2)),
            "Layout(Shard(2), SlotUnits { recorded: 2, required: 3 }): the layout of shard 2: slot_units 2 is not \
             3, which is 1 + entries / 41, rounded up"
                .into(),
        ),
        (
            Box::new(|d| drop(d["report_keys"].as_array_mut().unwrap().pop())),
            "MissingKey(Host(12)): host 12 has no entry in `report_keys` or none in `request_keys`; a host that \
             `hosts` or either list names has one in each"
                .into(),
        ),
        (
            Box::new(|d| d["report_keys"][1]["host"] = json!(11)),
            format!("DuplicateKey(Host(11)): {pair} holds two entries of host 11"),
        ),
        (
            Box::new(|d| d["request_keys"][0]["key"] = d["report_keys"][0]["key"].clone()),
            format!(
                "SharedKey(Host(11)): a key of host 11 repeats the key of an earlier entry of {pair}; no two keys \
                 of the file are equal"
            ),
        ),
        (
            Box::new(|d| {
                for (list, digits) in [("report_keys", "13"), ("request_keys", "a3")] {
                    let keys = d[list].as_array_mut().unwrap();
                    keys.push(json!({ "host": 13, "key": key(digits) }));
                }
            }),
            "UnlistedKey(Host(13)): `report_keys` and `request_keys` hold a key of host 13, which `hosts` does \
             not list"
                .into(),
        ),
        (
            Box::new(|d| d["shards"] = shards(4097)),
            "TooMany: more than 4096 entries of `hosts`, more than 8192 of `report_keys` and `request_keys` \
             together, or more than 4096 of `shards`"
                .into(),
        ),
    ];
    for (edit, line) in refused {
        scratch.directory(|directory| edit(directory));
        assert_eq!(
            load(&path).err().unwrap().to_string(),
            format!(
                "directory file: refused: {line}; `directory` names {}",
                scratch.path().join("directory.json").display()
            )
        );
    }
    let admitted: [Edit<'_>; 2] = [
        Box::new(|d| d["host_roles_max"] = json!(128)),
        Box::new(|d| d["shards"] = shards(4096)),
    ];
    for edit in admitted {
        scratch.directory(|directory| edit(directory));
        let loaded = load(&path).err();
        assert!(loaded.is_none(), "{loaded:?}");
    }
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
        matches!(&error, ConfigError::DirectoryZone { config, directory, .. } if config.0 == 1 && directory.0 == 2),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        format!(
            "directory file: zone 2, the configuration's zone is 1; `directory` names {}",
            scratch.path().join("directory.json").display()
        )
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
    let key = format!(
        "status key file: {shared}; `status_key` names {}",
        scratch.path().join("status.key").display()
    );
    let path = scratch.config(|config| config["name"] = json!("eu-west-1a"));
    assert!(named(&path).starts_with("configuration field \"name\": invalid value: "));
    widen("status.key", 0o640);
    assert_eq!(named(&path), key);
    scratch.directory(|directory| directory["zone_hold"] = json!(true));
    assert_eq!(named(&path), key);
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
    });
    widen("status.key", 0o640);
    assert_eq!(
        named(&path),
        "zone configuration refused: Zero(TickUs): tick_us is 0"
    );
    widen("directory.json", 0o640);
    assert_eq!(
        named(&path),
        format!(
            "directory file: {shared}; `directory` names {}",
            scratch.path().join("directory.json").display()
        )
    );
    scratch.config(|config| {
        config["name"] = json!("eu-west-1a");
        config["tick_us"] = json!(0);
        config["table"] = json!("x");
    });
    widen("status.key", 0o640);
    widen("directory.json", 0o640);
    assert!(named(&path).starts_with("configuration field \"table\": invalid value: "));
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

/// Sets the member `path` names in `config`, its parts joined by `.`, to `value`.
fn set(config: &mut serde_json::Value, path: &str, value: serde_json::Value) {
    let mut member = config;
    for part in path.split('.') {
        member = &mut member[part];
    }
    *member = value;
}

/// A refused check of the zone's values prints, behind its name, what it compared: each value under the name of
/// its field in the file, and a value the file leaves to its default marked as one. Each row changes one field
/// of the fixture. Its line is written by hand from the rule the check's documentation states, the fixture's
/// values and the owner defaults. Its last value is the nearest one on the other side of the rule, which loads:
/// a sentence whose word for the relation differs from the check's, `above` for `at or above`, fails its row.
/// A row with no such value states a sum or a product past `u64`, or the rule of a name.
#[test]
fn a_refused_zone_check_states_the_values_it_compared_under_the_file_s_names() {
    let scratch = Scratch::new("zone-sentences");
    let unstated = "(default, the file states none)";
    let target = format!("standby_target_us 600000000 {unstated}");
    let hold = |numerator: u32, denominator: u32| json!({ "numerator": numerator, "denominator": denominator });
    let rows: Vec<(&str, serde_json::Value, String, Option<serde_json::Value>)> = vec![
        ("host_hold", hold(0, 4), "Zero(HostHold): host_hold has a numerator or a denominator of 0".into(), Some(hold(1, 4))),
        ("population_cap", json!(0), "Zero(PopulationCap): population_cap is 0".into(), Some(json!(1))),
        ("owner.retry_max", json!(0), "Bounds(Zero(RetryMax)): owner.retry_max is 0".into(), Some(json!(1))),
        (
            "owner.window",
            json!(35),
            "Bounds(WindowTooShort { window: 35, needed_above: 35 }): owner.window 35 is not above 35, \
             owner.report_period 20 + owner.report_deadline 10 + owner.clock_error 5"
                .into(),
            Some(json!(36)),
        ),
        (
            "owner.report_period",
            json!(u64::MAX),
            "Bounds(Overflow): owner.report_period 18446744073709551615 + owner.report_deadline 10 + \
             owner.clock_error 5 is above 18446744073709551615"
                .into(),
            None,
        ),
        ("owner.registrant_max", json!(2), "PairCap: owner.registrant_max 2 is below 3".into(), Some(json!(3))),
        (
            "replacement.slots",
            json!(2),
            "Layout(TooFewSlots { slots: 2 }): replacement.slots 2 is below 3".into(),
            Some(json!(3)),
        ),
        (
            "replacement.slot_units",
            json!(2),
            "Layout(SlotUnits { recorded: 2, required: 3 }): replacement.slot_units 2 is not 3, which is 1 + \
             replacement.entries / 41, rounded up"
                .into(),
            Some(json!(3)),
        ),
        (
            "replacement.units",
            json!(17),
            "Layout(BelowFloor { units: 17, floor: 18 }): replacement.units 17 is below 18, 9 + replacement.slots \
             × replacement.slot_units"
                .into(),
            None,
        ),
        (
            "replacement.units",
            json!(18),
            "Layout(NoDeltaBlock { units: 18 }): replacement.units 18 is 9 + replacement.slots × \
             replacement.slot_units, which leaves no unit behind the checkpoint slots"
                .into(),
            Some(json!(19)),
        ),
        ("fresh_periods", json!(1), "FreshPeriods: fresh_periods 1 is below 2".into(), Some(json!(2))),
        (
            "silent_periods",
            json!(3),
            format!("SilentPeriods: silent_periods 3 is not above fresh_periods 3 {unstated}"),
            Some(json!(4)),
        ),
        ("loss_ticks", json!(1), "LossTicks: loss_ticks 1 is below 2".into(), Some(json!(2))),
        (
            "report_period_us",
            json!(9_999_999),
            format!("Tick: tick_us 10000000 {unstated} is above report_period_us 9999999"),
            Some(json!(10_000_000)),
        ),
        (
            "tick_us",
            json!(10_000_001),
            "Tick: tick_us 10000001 is above report_period_us 10000000".into(),
            Some(json!(10_000_000)),
        ),
        (
            "stopped_dwell_us",
            json!(600_000_000),
            format!("Dwell(StoppedDwellUs): stopped_dwell_us 600000000 is not below {target}"),
            Some(json!(599_999_999)),
        ),
        (
            "impaired_dwell_us",
            json!(600_000_000),
            format!("Dwell(ImpairedDwellUs): impaired_dwell_us 600000000 is not below {target}"),
            Some(json!(599_999_999)),
        ),
        (
            "standby_target_us",
            json!(300_000_000),
            format!(
                "Dwell(StoppedDwellUs): stopped_dwell_us 300000000 {unstated} is not below standby_target_us 300000000"
            ),
            Some(json!(300_000_001)),
        ),
        (
            "absent_ticks",
            json!(61),
            format!(
                "Dwell(AbsentTicks): (absent_ticks 61 - 1) × tick_us 10000000 {unstated} is 600000000, which is not \
                 below {target}"
            ),
            Some(json!(60)),
        ),
        (
            "loss_ticks",
            json!(61),
            format!(
                "Dwell(LossTicks): (loss_ticks 61 - 1) × tick_us 10000000 {unstated} is 600000000, which is not \
                 below {target}"
            ),
            Some(json!(60)),
        ),
        (
            "attach_stuck_us",
            json!(30_000_000),
            format!("AttachStuck: attach_stuck_us 30000000 is not above attach_settle_us 30000000 {unstated}"),
            Some(json!(30_000_001)),
        ),
        (
            "attach_settle_us",
            json!(900_000_000),
            format!("AttachStuck: attach_stuck_us 900000000 {unstated} is not above attach_settle_us 900000000"),
            Some(json!(899_999_999)),
        ),
        (
            "detach_settle_us",
            json!(120_000_000),
            "DetachSettle: detach_settle_us 120000000 is not above 120000000".into(),
            Some(json!(120_000_001)),
        ),
        (
            "detach_settle_us",
            json!(6_148_914_691_236_517_206_u64),
            "FenceBound: detach_settle_us 6148914691236517206 × 3 is above 18446744073709551615".into(),
            Some(json!(6_148_914_691_236_517_205_u64)),
        ),
        (
            "debt_max_us",
            json!(300_000_000),
            format!("DebtMax: debt_max_us 300000000 is not above detach_settle_us 300000000 {unstated}"),
            Some(json!(300_000_001)),
        ),
        (
            "create_backoff_max_us",
            json!(59_999_999),
            format!("Backoff: create_backoff_max_us 59999999 is below create_backoff_us 60000000 {unstated}"),
            Some(json!(60_000_000)),
        ),
        (
            "create_attempts_max",
            json!(u32::MAX),
            "CreateAttempts: create_attempts_max 4294967295 is above 4294967294".into(),
            Some(json!(u32::MAX - 1)),
        ),
        ("host_hold", hold(1, 1), "HostHold: host_hold 1/1 is not below 1".into(), Some(hold(1, 2))),
        (
            "population_cap",
            json!(4097),
            "PopulationCap: population_cap 4097 is above 4096".into(),
            Some(json!(4096)),
        ),
        (
            "calls_per_tick",
            json!(4),
            format!("Calls: calls_per_tick 4 is not above enroll_inflight_max 4 {unstated}"),
            Some(json!(5)),
        ),
        (
            "enroll_inflight_max",
            json!(8),
            format!("Calls: calls_per_tick 8 {unstated} is not above enroll_inflight_max 8"),
            Some(json!(7)),
        ),
        (
            "report_period_us",
            json!(1_u64 << 62),
            format!(
                "Overflow: report_period_us 4611686018427387904 × silent_periods 6 {unstated} is above \
                 18446744073709551615"
            ),
            None,
        ),
        (
            "report_period_us",
            json!(1_u64 << 63),
            format!(
                "Overflow: report_period_us 9223372036854775808 × fresh_periods 3 {unstated} is above \
                 18446744073709551615"
            ),
            None,
        ),
        (
            "report_period_us",
            json!(100_000_000),
            format!(
                "Silence: report_period_us 100000000 × silent_periods 6 {unstated} is 600000000, which is not below \
                 {target}"
            ),
            Some(json!(99_999_999)),
        ),
        (
            "name",
            json!("US-EAST-1A"),
            "Name: name is empty, is longer than 63 bytes or holds a byte other than a lowercase ASCII letter, a \
             digit or `-`"
                .into(),
            None,
        ),
    ];
    for (field, refused, line, admitted) in rows {
        let error = refusal(&scratch, |config| set(config, field, refused.clone()));
        assert_eq!(
            error.to_string(),
            format!("zone configuration refused: {line}"),
            "{field} = {refused}"
        );
        if let Some(admitted) = admitted {
            let path = scratch.config(|config| set(config, field, admitted.clone()));
            let loaded = load(&path).err();
            assert!(loaded.is_none(), "{field} = {admitted}: {loaded:?}");
        }
    }
}

/// A zero is refused under the name the file gives its field. The check's name is that name in the form of a
/// Rust variant, so each line is derived here from the field's name alone: a field printed under another field's
/// name fails.
#[test]
fn a_zero_is_refused_under_the_name_the_file_gives_its_field() {
    let scratch = Scratch::new("zero-names");
    let fields = [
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
        "standbys_per_host_max",
        "population_cap",
        "writes_per_tick",
        "calls_per_tick",
    ];
    for field in fields {
        let check: String = field
            .split('_')
            .flat_map(|word| {
                let (first, rest) = word.split_at(1);
                [first.to_ascii_uppercase(), rest.to_owned()]
            })
            .collect();
        let error = refusal(&scratch, |config| config[field] = json!(0));
        assert_eq!(
            error.to_string(),
            format!("zone configuration refused: Zero({check}): {field} is 0")
        );
    }
}

/// A file that states no `population_cap` takes the directory's shard count, so a directory that lists no shard
/// is refused at the cap. The line opens with the file that holds the cause, the directory file, and says that
/// a cap stated in the configuration adds no shard: that cap passes the check over a zone with none.
#[test]
fn a_directory_without_shards_is_named_at_the_cap_the_file_does_not_state() {
    let scratch = Scratch::new("no-shards");
    let path = scratch.config(|_| {});
    scratch.directory(|directory| directory["shards"] = json!([]));
    assert_eq!(
        load(&path).err().unwrap().to_string(),
        "zone configuration refused: Zero(PopulationCap): the directory file lists no shard, its `shards` is \
         empty, so population_cap, which the configuration leaves to the directory's shard count, is 0; a \
         population_cap stated in the configuration adds no shard"
    );
}

/// A refused directory file or status key file is named by the member of the configuration that holds its path
/// and by that path as the configuration states it, a relative one included. The line opens with the
/// configuration's path, and the file to open is another one.
#[test]
fn a_refused_input_file_is_named_by_its_member_of_the_configuration_and_its_path() {
    let scratch = Scratch::new("named-files");
    let directory = refusal(&scratch, |config| {
        config["directory"] = json!("directory.json");
    });
    assert_eq!(
        directory.to_string(),
        "directory file: the path is not absolute; `directory` names directory.json"
    );
    let key = refusal(&scratch, |config| {
        config["status_key"] = json!("status.key");
    });
    assert_eq!(
        key.to_string(),
        "status key file: the path is not absolute; `status_key` names status.key"
    );
    let path = scratch.config(|_| {});
    scratch.write("status.key", "abcd\n");
    assert_eq!(
        load(&path).err().unwrap().to_string(),
        format!(
            "status key file: expected 64 lowercase hexadecimal digits; `status_key` names {}",
            scratch.path().join("status.key").display()
        )
    );
}
