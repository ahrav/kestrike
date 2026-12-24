use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use serde_json::{Value, json};

use super::{Change, Checked, Refused, Words};
use crate::file::FileError;
use crate::fixture::{DIRECTORY, Scratch};

fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> Result<Checked, Refused> {
    let prior = prior.map(Path::to_owned);
    super::check(
        config,
        candidate,
        &Words {
            prior,
            ..Words::default()
        },
    )
}

fn sha256sum(path: &Path) -> String {
    let output = crate::state::tests::spawned(Command::new("sha256sum").arg(path)).unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text.split(' ').next().unwrap().to_owned()
}

fn written(scratch: &Scratch, name: &str, edit: impl FnOnce(&mut Value)) -> PathBuf {
    let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
    edit(&mut directory);
    scratch.write(name, &directory.to_string())
}

fn candidate(scratch: &Scratch, edit: impl FnOnce(&mut Value)) -> PathBuf {
    written(scratch, "candidate.json", edit)
}

const NEW_KEY: &str = "9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c";

#[test]
fn a_successor_is_admitted_with_one_phrase_for_each_change() {
    let scratch = Scratch::new("check-successor");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(6);
        directory["zone_hold"] = json!(true);
        directory["hosts"][0]["partition"] = json!(9);
        directory["hosts"][1]["state"] = json!("draining");
        directory["hosts"].as_array_mut().unwrap().push(json!({
            "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 0, "state": "active"
        }));
        directory["report_keys"][0]["key"] = json!(NEW_KEY);
        for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
            let key = json!({ "host": 13, "key": digit.repeat(64) });
            directory[list].as_array_mut().unwrap().push(key);
        }
        directory["shards"][1]["shard"] = json!(3);
    });
    let phrases = [
        "version 1 -> 6",
        "zone_hold false -> true",
        "host 11 partition 1 -> 9",
        "host 12 state active -> draining",
        "host 13 added, active, instance i-0000000000000000d, zone 1, partition 3, color 0, report key SHA-256 of \
         its 32 bytes deb0e38ced1e41de6f92e70e80c418d2d356afaaa99e26f5939dbc7d3ef4772a, request key SHA-256 of its \
         32 bytes bb391415c05e39d77ca17381d3be3f7d0cd5e5332e5a579311adaa0aa62106e9",
        "host 11 report key replaced, SHA-256 of its 32 bytes \
         ce7ee39cb8c5c4b32f954bf04d50757df852fc8472c2f22b56df1665cdb00029",
        "shard 3 added, units 64, slots 3, slot_units 3, entries 64",
        "shard 2 removed",
    ];
    let expected = Checked {
        compared: scratch.path().join("directory.json"),
        change: Change::Succeeds(phrases.map(str::to_owned).to_vec()),
        digest: sha256sum(&next),
    };
    assert_eq!(check(&config, &next, None).unwrap(), expected);
    assert_eq!(expected.digest.len(), 64);
}

#[test]
fn a_candidate_equal_to_the_compared_file_repeats_it() {
    let scratch = Scratch::new("check-repeat");
    let config = scratch.config(|_| {});
    let same = candidate(&scratch, |_| {});
    let checked = check(&config, &same, None).unwrap();
    assert_eq!(checked.change, Change::Repeats(1));
    assert_eq!(
        checked.to_string(),
        format!(
            "a loop that last admitted directory file {} admits it: it repeats version 1, with the same listing \
             and keys",
            scratch.path().join("directory.json").display()
        )
    );
}

#[test]
fn a_candidate_the_loop_refuses_by_succession_reads_the_loop_s_refusal() {
    let scratch = Scratch::new("check-succession");
    let config = scratch.config(|_| {});
    let retire = |directory: &mut Value| {
        directory["version"] = json!(4);
        directory["hosts"][1]["state"] = json!("retired");
    };
    let compared = scratch.directory(retire);
    let host = |number| Host::new(number).unwrap();
    let cases: [(u64, &str, Value, SuccessionRefusal); 6] = [
        (4, "/zone_hold", json!(true), SuccessionRefusal::Version),
        (3, "/zone_hold", json!(false), SuccessionRefusal::Version),
        (
            5,
            "/hosts",
            json!([]),
            SuccessionRefusal::Departed(host(11)),
        ),
        (
            5,
            "/hosts/1/state",
            json!("active"),
            SuccessionRefusal::Unretired(host(12)),
        ),
        (
            5,
            "/hosts/0/instance",
            json!("i-0000000000000000f"),
            SuccessionRefusal::Reassigned(host(11)),
        ),
        (
            5,
            "/hosts/0/zone",
            json!(2),
            SuccessionRefusal::Rezoned(host(11)),
        ),
    ];
    for (version, field, value, expected) in cases {
        let next = candidate(&scratch, |directory| {
            retire(directory);
            directory["version"] = json!(version);
            if field == "/hosts" {
                directory["report_keys"] = json!([]);
                directory["request_keys"] = json!([]);
            }
            *directory.pointer_mut(field).unwrap() = value;
        });
        let refused = check(&config, &next, None).unwrap_err();
        assert!(
            matches!(&refused, Refused::Succession(over, refusal) if *over == compared && *refusal == expected),
            "{expected:?}: {refused}"
        );
        let text = refused.to_string();
        let opens = format!("refused by succession ({expected:?}) over directory file ");
        assert!(text.starts_with(&opens), "{text}");
        assert!(text.ends_with("and every retired host retired"), "{text}");
    }
}

#[test]
fn a_candidate_that_fails_a_directory_check_is_refused_by_that_check() {
    let scratch = Scratch::new("check-candidate");
    let config = scratch.config(|_| {});
    let cases = [
        (
            "/report_keys/0/key",
            json!(&NEW_KEY[1..]),
            "the report key of host 11: expected 64 lowercase hexadecimal digits",
        ),
        (
            "/request_keys",
            json!([]),
            "refused: MissingKey(Host(11)): host 11 lacks a report key or a request key",
        ),
        ("/zone", json!(2), "zone 2, the configuration's zone is 1"),
        ("/format", json!(1), "format 1, expected 2"),
    ];
    let failed = |path: &Path, expected: &str| {
        let refused = check(&config, path, None).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("failed a check of the directory file: {expected}")
        );
    };
    for (field, value, expected) in cases {
        let edit = |directory: &mut Value| *directory.pointer_mut(field).unwrap() = value;
        failed(&candidate(&scratch, edit), expected);
    }
    let shared = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o644)).unwrap();
    failed(&shared, &FileError::Shared.to_string());
    failed(&PathBuf::from("candidate.json"), "the path is not absolute");
}

#[test]
fn a_compared_file_that_fails_a_check_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-uncompared");
    let config = scratch.config(|_| {});
    let configured = scratch.write("directory.json", "{}");
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    let refused = check(&config, &next, None).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "uncompared: it passes the directory file's checks, and directory file {} fails one: missing field \
             `format` at line 1 column 2",
            configured.display()
        )
    );
}

#[test]
fn a_configuration_that_fails_its_read_is_refused_ahead_of_the_candidate() {
    let scratch = Scratch::new("check-config");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::remove_file(&config).unwrap();
    let refused = check(&config, &next, None).unwrap_err();
    assert!(matches!(&refused, Refused::Config(_)), "{refused}");
    let text = refused.to_string();
    assert!(text.starts_with("configuration file: "), "{text}");
}

#[test]
fn a_repair_of_a_reassigned_host_is_admitted_over_the_kept_copy_and_refused_over_the_refused_file()
{
    let scratch = Scratch::new("check-prior");
    let config = scratch.config(|_| {});
    let kept = written(&scratch, "kept.json", |d| d["version"] = json!(4));
    let refused_file = scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    let repair = candidate(&scratch, |d| d["version"] = json!(6));
    let expected = Checked {
        compared: kept.clone(),
        change: Change::Succeeds(vec!["version 4 -> 6".to_owned()]),
        digest: sha256sum(&repair),
    };
    assert_eq!(check(&config, &repair, Some(&kept)).unwrap(), expected);
    let refused = check(&config, &repair, None).unwrap_err();
    assert!(
        matches!(
            &refused,
            Refused::Succession(compared, SuccessionRefusal::Reassigned(host))
                if *compared == refused_file && host.get() == 11
        ),
        "{refused}"
    );
}

#[test]
fn a_prior_of_another_zone_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-prior-zone");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |d| d["version"] = json!(2));
    let other = written(&scratch, "kept.json", |d| d["zone"] = json!(2));
    let refused = check(&config, &next, Some(&other)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "uncompared: it passes the directory file's checks, and directory file {} fails one: zone 2, the \
             configuration's zone is 1",
            other.display()
        )
    );
}

fn planted() -> Vec<(&'static str, Value)> {
    vec![
        ("/version", json!(2)),
        ("/zone_hold", json!(true)),
        ("/host_roles_max", json!(11)),
        ("/hosts/0/host", json!(13)),
        ("/hosts/0/instance", json!("i-0000000000000000f")),
        ("/hosts/0/partition", json!(7)),
        ("/hosts/0/color", json!(7)),
        ("/hosts/1/state", json!("draining")),
        ("/hosts/1/state", json!("retired")),
        ("/hosts/1/zone", json!(2)),
        ("/report_keys/0/key", json!(NEW_KEY)),
        ("/request_keys/0/key", json!(NEW_KEY)),
        ("/shards/0/shard", json!(3)),
        ("/shards/0/layout/units", json!(128)),
        ("/shards/0/layout/slots", json!(4)),
    ]
}

#[test]
fn a_first_file_ends_at_0_with_its_whole_listing_and_each_planted_value_reads_apart() {
    let scratch = Scratch::new("check-first");
    let config = scratch.config(|_| {});
    let configured = scratch.path().join("directory.json");
    fs::remove_file(&configured).unwrap();
    let host = |number| Host::new(number).unwrap();
    let line = |edit: &dyn Fn(&mut Value)| {
        let first = candidate(&scratch, edit);
        let mut words = Words::default();
        if let Err(Refused::Retire { unnamed, unretired }) = super::check(&config, &first, &words) {
            assert_eq!(
                (unnamed.as_slice(), unretired),
                ([host(12)].as_slice(), vec![])
            );
            words.retire = unnamed;
        }
        let checked = super::check(&config, &first, &words).unwrap();
        assert!(matches!(checked.change, Change::First(_)), "{checked}");
        assert_eq!(checked.compared, configured);
        checked.to_string()
    };
    let key = "SHA-256 of its 32 bytes";
    let approved = line(&|_| {});
    assert_eq!(
        approved,
        format!(
            "no directory file stands at {}, so a run that starts on it admits it as its first directory, \
             compared with no earlier directory: version 1; zone_hold false; host_roles_max 10; host 11 listed, \
             active, instance i-0000000000000000b, zone 1, partition 1, color 0, report key {key} \
             02d449a31fbb267c8f352e9968a79e3e5fc95c1bbeaa502fd6454ebde5a4bedc, request key {key} \
             52fe6094743bfd4f9be4321d98adc7e23c1ab622b0ba830e271d1ee1cbfd7850; host 12 listed, active, instance \
             i-0000000000000000c, zone 1, partition 2, color 1, report key {key} \
             b6acca81a0939a856c35e4c4188e95b91731aab1d4629a4cee79dd09ded4fc94, request key {key} \
             ce09bf69797db85e32328576dd1899c740ccd67e537a114a30d38fa3171109ab; shard 1 listed, units 64, slots 3, \
             slot_units 3, entries 64; shard 2 listed, units 64, slots 3, slot_units 3, entries 64",
            configured.display()
        )
    );
    let mut lines = vec![approved];
    for (field, value) in planted() {
        let wrong = line(&|directory: &mut Value| {
            if field == "/hosts/0/host" {
                for list in ["report_keys", "request_keys"] {
                    directory[list][0]["host"] = value.clone();
                }
            }
            *directory.pointer_mut(field).unwrap() = value.clone();
        });
        assert!(!lines.contains(&wrong), "{field} {value}: {wrong}");
        lines.push(wrong);
    }
    let exchanged = line(&|directory: &mut Value| {
        let hosts = directory["hosts"].as_array_mut().unwrap();
        let (first, second) = (hosts[0]["instance"].take(), hosts[1]["instance"].take());
        (hosts[0]["instance"], hosts[1]["instance"]) = (second, first);
    });
    assert!(!lines.contains(&exchanged), "{exchanged}");
}

#[test]
fn a_configured_path_that_holds_an_entry_which_fails_its_read_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-first-entry");
    let config = scratch.config(|_| {});
    let configured = scratch.path().join("directory.json");
    let first = candidate(&scratch, |_| {});
    let uncompared = || {
        let refused = check(&config, &first, None).unwrap_err();
        assert!(matches!(refused, Refused::Uncompared(..)), "{refused}");
    };
    fs::remove_file(&configured).unwrap();
    std::os::unix::fs::symlink(scratch.path().join("absent.json"), &configured).unwrap();
    uncompared();
    fs::remove_file(&configured).unwrap();
    fs::create_dir(&configured).unwrap();
    uncompared();
    fs::remove_dir(&configured).unwrap();
    let kept = scratch.path().join("kept.json");
    let refused = check(&config, &first, Some(&kept)).unwrap_err();
    assert!(matches!(refused, Refused::Uncompared(..)), "{refused}");
    assert!(matches!(
        check(&config, &first, None).unwrap().change,
        Change::First(_)
    ));
}

#[test]
fn a_change_that_retires_a_host_is_refused_until_a_word_names_exactly_that_host() {
    let scratch = Scratch::new("check-retire");
    let config = scratch.config(|_| {});
    let host = |number| Host::new(number).unwrap();
    let retiring = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
    });
    let with = |retire: &[u64]| {
        let retire = retire.iter().copied().map(host).collect();
        let words = Words {
            retire,
            ..Words::default()
        };
        super::check(&config, &retiring, &words)
    };
    let refused = |retire: &[u64], text: &str| {
        let refused = with(retire).unwrap_err();
        assert!(matches!(refused, Refused::Retire { .. }), "{refused}");
        assert_eq!(
            refused.to_string(),
            format!(
                "refused by the retirement rule: {text}; every later directory keeps a retired host retired"
            )
        );
    };
    let unnamed = "it sets host 12 to `retired` and no `--retire 12` names that host";
    let other = "`--retire 11` names a host that it leaves in another state";
    refused(&[], unnamed);
    refused(&[11], &format!("{unnamed}; {other}"));
    refused(&[12, 11], other);
    let admitted = with(&[12]).unwrap();
    let phrases = ["version 1 -> 2", "host 12 state active -> retired"];
    assert_eq!(
        admitted.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    let plain = candidate(&scratch, |directory| directory["version"] = json!(2));
    let words = Words {
        retire: vec![host(12)],
        ..Words::default()
    };
    let refused = super::check(&config, &plain, &words).unwrap_err();
    assert!(
        matches!(&refused, Refused::Retire { unnamed, unretired } if unnamed.is_empty() && *unretired == [host(12)]),
        "{refused}"
    );
}

#[test]
fn a_host_that_stays_retired_and_a_host_added_retired_differ_in_the_word_they_need() {
    let scratch = Scratch::new("check-retire-added");
    let config = scratch.config(|_| {});
    scratch.directory(|directory| directory["hosts"][0]["state"] = json!("retired"));
    let host = |number| Host::new(number).unwrap();
    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][0]["state"] = json!("retired");
        directory["hosts"].as_array_mut().unwrap().push(json!({
            "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 0, "state": "retired"
        }));
        for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
            let key = json!({ "host": 13, "key": digit.repeat(64) });
            directory[list].as_array_mut().unwrap().push(key);
        }
    });
    let refused = check(&config, &next, None).unwrap_err();
    assert!(
        matches!(&refused, Refused::Retire { unnamed, unretired } if *unnamed == [host(13)] && unretired.is_empty()),
        "{refused}"
    );
    let words = Words {
        retire: vec![host(13)],
        ..Words::default()
    };
    assert!(super::check(&config, &next, &words).is_ok());
}

#[test]
fn the_word_uncompared_admits_a_candidate_over_a_compared_file_that_fails_a_check_and_over_no_other()
 {
    let scratch = Scratch::new("check-uncompared-word");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    let words = Words {
        uncompared: true,
        ..Words::default()
    };
    let configured = scratch.path().join("directory.json");
    let passing = super::check(&config, &next, &words).unwrap_err();
    let unneeded = format!(
        "refused: `--uncompared` admits a candidate over a compared file that fails a check, and {} holds no such \
         file",
        configured.display()
    );
    assert_eq!(passing.to_string(), unneeded);
    fs::remove_file(&configured).unwrap();
    let absent = super::check(&config, &next, &words).unwrap_err();
    assert_eq!(absent.to_string(), unneeded);
    scratch.write("directory.json", "{}");
    let checked = super::check(&config, &next, &words).unwrap();
    let line = checked.to_string();
    let opens = format!(
        "uncompared: it passes the directory file's checks, and directory file {} fails one: missing field \
         `format` at line 1 column 2; under `--uncompared` a run that starts on it admits it as its first \
         directory, compared with no earlier directory: version 2; zone_hold false; host_roles_max 10; host 11 \
         listed, active, ",
        configured.display()
    );
    assert!(line.starts_with(&opens), "{line}");
    assert!(
        line.ends_with("shard 2 listed, units 64, slots 3, slot_units 3, entries 64"),
        "{line}"
    );
}
