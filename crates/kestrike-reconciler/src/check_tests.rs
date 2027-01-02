use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike::failover::records::{Host, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use kestrike::net::ownership::Shard;
use serde_json::{Value, json};

use super::{Change, Checked, Prior, Refused, Unlost, Words};
use crate::base::Unbased;
use crate::base::tests::{document, published, refusing};
use crate::change::Unkept;
use crate::file::FileError;
use crate::fixture::{DIRECTORY, Scratch};

fn recorded(path: &Path) -> Prior {
    let sha256 =
        fs::read(path).map_or_else(|_| "0".repeat(64), |bytes| kestrike_aws::sha256_hex(&bytes));
    Prior {
        path: path.to_owned(),
        sha256,
    }
}

fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> Result<Checked, Refused> {
    let prior = prior.map(recorded);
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
        "3 of at most 4096 hosts listed",
    ];
    let expected = Checked {
        zone: Zone(1),
        compared: scratch.path().join("directory.json"),
        disks: 0,
        change: Change::Succeeds(phrases.map(str::to_owned).to_vec()),
        outside: Vec::new(),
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
            "zone 1; a loop that last admitted directory file {} admits it: it repeats version 1, with the same \
             listing and keys",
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
        ("/format", json!(1), "format 1, expected 2 or 3"),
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
    refusing(&scratch, &kept);
    let phrases = ["version 4 -> 6", "2 of at most 4096 hosts listed"];
    let expected = Checked {
        zone: Zone(1),
        compared: kept.clone(),
        disks: 0,
        change: Change::Succeeds(phrases.map(str::to_owned).to_vec()),
        outside: Vec::new(),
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
    refusing(&scratch, &other);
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
        if let Err(Refused::Retire {
            unnamed, unretired, ..
        }) = super::check(&config, &first, &words)
        {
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
            "zone 1; no directory file stands at {}, so the candidate is compared with no earlier directory and \
             passes \
             the directory file's checks: version 1; zone_hold false; host_roles_max 10; host 11 listed, \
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
    scratch.directory(|directory| directory["hosts"][1]["state"] = json!("draining"));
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
    let other = "`--retire 11` names a host that it does not set to `retired`";
    refused(&[], unnamed);
    refused(&[11], &format!("{unnamed}; {other}"));
    refused(&[12, 11], other);
    let admitted = with(&[12]).unwrap();
    let phrases = [
        "version 1 -> 2",
        "host 12 state draining -> retired",
        "2 of at most 4096 hosts listed",
    ];
    assert_eq!(
        admitted.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    let plain = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("draining");
    });
    let words = Words {
        retire: vec![host(12)],
        ..Words::default()
    };
    let refused = super::check(&config, &plain, &words).unwrap_err();
    assert!(
        matches!(&refused, Refused::Retire { unnamed, unretired, .. } if unnamed.is_empty() && *unretired == [host(12)]),
        "{refused}"
    );
}

/// The compared fixture lists hosts 11 and 12 as `active`.
#[test]
fn a_retirement_is_admitted_for_a_host_the_compared_directory_lists_draining_and_for_no_other_without_the_word_lost()
 {
    let scratch = Scratch::new("check-retire-undrained");
    let config = scratch.config(|_| {});
    let host = |number| Host::new(number).unwrap();
    let retiring = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
    });
    let with = |candidate: &Path, retire: &[u64], lost: &[u64]| {
        let hosts = |numbers: &[u64]| numbers.iter().copied().map(host).collect();
        let words = Words {
            retire: hosts(retire),
            lost: hosts(lost),
            ..Words::default()
        };
        super::check(&config, candidate, &words)
    };
    let rule = |parts: &str| {
        format!(
            "refused by the retirement rule: {parts}; every later directory keeps a retired host retired"
        )
    };
    let undrained = "it sets host 12 to `retired`, which the compared directory does not list `draining`, and no \
                     `--lost 12` names that host";
    let neighbour = with(&retiring, &[12], &[]).unwrap_err();
    assert!(
        matches!(&neighbour, Refused::Retire { undrained, .. } if *undrained == [host(12)]),
        "{neighbour}"
    );
    assert_eq!(neighbour.to_string(), rule(undrained));
    let other = "`--lost 11` names a host that it does not set to `retired`";
    assert_eq!(
        with(&retiring, &[12], &[11]).unwrap_err().to_string(),
        rule(&format!("{undrained}; {other}"))
    );
    let lost = with(&retiring, &[12], &[12]).unwrap();
    let phrases = [
        "version 1 -> 2",
        "host 12 state active -> retired",
        "host 12 is retired with no drain under `--lost 12`, the word for a host whose instance \
         i-0000000000000000c reads terminated; this command reads no instance",
        "2 of at most 4096 hosts listed",
    ];
    assert_eq!(
        lost.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    scratch.directory(|directory| directory["hosts"][1]["state"] = json!("draining"));
    let drained = with(&retiring, &[12], &[]).unwrap();
    assert!(
        matches!(&drained.change, Change::Succeeds(phrases) if phrases[1] == "host 12 state draining -> retired"),
        "{drained}"
    );
    let unneeded = "`--lost 12` names a host that the compared directory lists `draining`, which `--retire 12` \
                    alone retires";
    assert_eq!(
        with(&retiring, &[12], &[12]).unwrap_err().to_string(),
        rule(unneeded)
    );
    let kept = written(&scratch, "kept.json", |_| {});
    scratch.directory(|directory| {
        directory["version"] = json!(5);
        directory["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    refusing(&scratch, &kept);
    let over = |lost: &[u64]| {
        let words = Words {
            prior: Some(recorded(&kept)),
            retire: vec![host(12)],
            lost: lost.iter().copied().map(host).collect(),
            ..Words::default()
        };
        let repair = candidate(&scratch, |directory| {
            directory["version"] = json!(6);
            directory["hosts"][1]["state"] = json!("retired");
        });
        super::check(&config, &repair, &words)
    };
    assert_eq!(over(&[]).unwrap_err().to_string(), rule(undrained));
    assert_eq!(over(&[12]).unwrap().compared, kept);
}

#[test]
fn a_lost_word_for_a_drained_host_is_refused_in_words_that_hold_for_that_host() {
    let scratch = Scratch::new("check-lost-drained-words");
    let config = scratch.config(|_| {});
    scratch.directory(|directory| directory["hosts"][1]["state"] = json!("draining"));
    let retiring = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
    });
    let host = Host::new(12).unwrap();
    let words = Words {
        retire: vec![host],
        lost: vec![host],
        ..Words::default()
    };
    let refused = super::check(&config, &retiring, &words).unwrap_err();
    let line = refused.to_string();
    assert!(line.contains("`--lost 12` names a host"), "{line}");
    assert!(!line.contains("does not set to `retired`"), "{line}");
    assert!(!line.contains("does not list it `draining`"), "{line}");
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
        matches!(
            &refused,
            Refused::Retire { unnamed, unretired, undrained, unlost }
                if *unnamed == [host(13)] && unretired.is_empty() && *undrained == [host(13)] && unlost.is_empty()
        ),
        "{refused}"
    );
    let mut words = Words {
        retire: vec![host(13)],
        ..Words::default()
    };
    let unlisted = super::check(&config, &next, &words).unwrap_err();
    assert!(
        matches!(&unlisted, Refused::Retire { unnamed, undrained, .. } if unnamed.is_empty() && *undrained == [host(13)]),
        "{unlisted}"
    );
    words.lost = vec![host(13)];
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
        "zone 1; uncompared: it passes the directory file's checks, and directory file {} fails one: missing \
         field `format` at line 1 column 2; under `--uncompared` the candidate is compared with no earlier \
         directory and passes the directory file's checks: version 2; zone_hold false; host_roles_max 10; host 11 \
         listed, active, ",
        configured.display()
    );
    assert!(line.starts_with(&opens), "{line}");
    assert!(
        line.ends_with("shard 2 listed, units 64, slots 3, slot_units 3, entries 64"),
        "{line}"
    );
    let retired = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["hosts"][0]["state"] = json!("retired");
    });
    let host = Host::new(11).unwrap();
    let unnamed = super::check(&config, &retired, &words).unwrap_err();
    assert!(
        matches!(&unnamed, Refused::Retire { unnamed, unretired, .. } if *unnamed == [host] && unretired.is_empty()),
        "{unnamed}"
    );
    let named = Words {
        retire: vec![host],
        ..words
    };
    let listed = super::check(&config, &retired, &named).unwrap().to_string();
    assert!(listed.contains("; host 11 listed, retired, "), "{listed}");
    let lost = Words {
        lost: vec![host],
        ..named
    };
    let unlost = super::check(&config, &retired, &lost).unwrap_err();
    assert!(
        matches!(&unlost, Refused::Retire { undrained, unlost, .. } if undrained.is_empty() && *unlost == [(host, Unlost::Uncompared)]),
        "{unlost}"
    );
    assert_eq!(
        unlost.to_string(),
        "refused by the retirement rule: `--lost 11` names a host where the candidate is compared with no earlier \
         directory, which lists no state for it; every later directory keeps a retired host retired"
    );
}

#[test]
fn the_words_prior_and_uncompared_exclude_each_other_whatever_the_prior_holds() {
    let scratch = Scratch::new("check-pair");
    let config = scratch.config(|_| {});
    let refused_by_succession = candidate(&scratch, |directory| {
        directory["zone_hold"] = json!(true);
    });
    let malformed = scratch.write("kept.json", "{}");
    let absent = scratch.path().join("absent.json");
    for prior in [&malformed, &absent] {
        let words = Words {
            prior: Some(recorded(prior)),
            uncompared: true,
            ..Words::default()
        };
        let refused = super::check(&config, &refused_by_succession, &words).unwrap_err();
        assert!(matches!(refused, Refused::Pair), "{refused}");
    }
}

fn status_document(scratch: &Scratch) -> PathBuf {
    scratch.path().join("state").join("status.json")
}

fn based(refused: &Refused) -> &Unbased {
    match refused {
        Refused::Base(unbased) => unbased,
        other => panic!("{other}"),
    }
}

type Edit<'a> = &'a dyn Fn(&mut Value);

#[test]
fn under_prior_the_copy_the_loop_holds_goes_in_and_each_other_copy_is_refused_with_both_digests() {
    let scratch = Scratch::new("check-prior-base");
    let config = scratch.config(|_| {});
    let older = written(&scratch, "kept.older.json", |d| d["version"] = json!(4));
    let admitted = written(&scratch, "kept.admitted.json", |d| d["version"] = json!(5));
    let reassigned = |d: &mut Value| {
        d["version"] = json!(6);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    };
    let of_refused = written(&scratch, "kept.refused.json", reassigned);
    scratch.directory(reassigned);
    refusing(&scratch, &admitted);
    let repair = candidate(&scratch, |d| d["version"] = json!(7));
    let checked = check(&config, &repair, Some(&admitted)).unwrap();
    assert_eq!(checked.compared, admitted);
    let phrases = ["version 5 -> 7", "2 of at most 4096 hosts listed"];
    assert_eq!(
        checked.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    let held = sha256sum(&admitted);
    for wrong in [&older, &of_refused] {
        let refused = check(&config, &repair, Some(wrong)).unwrap_err();
        let ends = format!(
            "the status document {} reads `refused` and its loop holds version 5, SHA-256 {held}; the bytes of {} \
             have SHA-256 {}",
            status_document(&scratch).display(),
            wrong.display(),
            sha256sum(wrong)
        );
        assert!(matches!(based(&refused), Unbased::Unheld { .. }));
        assert!(refused.to_string().ends_with(&ends), "{refused}");
    }
    scratch.directory(|d| d["version"] = json!(5));
    let healthy = json!({ "outcome": "admitted", "version": 5 });
    let loop_holds = json!({ "version": 5, "sha256": held });
    let now_us = crate::run::wall_us();
    published(
        &scratch,
        &document(&scratch, &healthy, &loop_holds, now_us).to_string(),
    );
    for copy in [&of_refused, &admitted] {
        let refused = check(&config, &repair, Some(copy)).unwrap_err();
        let names = format!("reads `admitted` and its loop holds version 5, SHA-256 {held}; ");
        assert!(refused.to_string().contains(&names), "{refused}");
    }
}

#[test]
fn the_repair_of_an_edit_the_loop_refuses_though_the_file_follows_the_kept_copy_goes_in_under_it() {
    let scratch = Scratch::new("check-prior-installed");
    let config = scratch.config(|_| {});
    let kept = written(&scratch, "kept.json", |d| d["version"] = json!(5));
    let installed = scratch.directory(|d| {
        d["version"] = json!(6);
        d["zone_hold"] = json!(true);
    });
    let repair = candidate(&scratch, |d| d["version"] = json!(7));
    refusing(&scratch, &kept);
    let checked = check(&config, &repair, Some(&kept)).unwrap();
    assert_eq!(checked.compared, kept);
    let phrases = ["version 5 -> 7", "2 of at most 4096 hosts listed"];
    assert_eq!(
        checked.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    let loop_holds = json!({ "version": 5, "sha256": sha256sum(&kept) });
    let stands = sha256sum(&installed);
    let refusal =
        |sha256: &str| json!({ "outcome": "refused", "check": "Disks", "sha256": sha256 });
    let publish = |read: &Value, age_us: u64| {
        let observed_at_us = crate::run::wall_us() - age_us;
        let text = document(&scratch, read, &loop_holds, observed_at_us).to_string();
        published(&scratch, &text);
    };
    let before = "e".repeat(64);
    publish(&refusal(&before), 0);
    let earlier = check(&config, &repair, Some(&kept)).unwrap_err();
    assert!(
        matches!(
            based(&earlier),
            Unbased::Standing { read: Some(read), stands: Some(stood), .. }
                if *read == before && *stood == stands
        ),
        "{earlier}"
    );
    publish(&refusal(&stands), 31_000_000);
    let late = check(&config, &repair, Some(&kept)).unwrap_err();
    assert!(
        matches!(
            based(&late),
            Unbased::Late {
                bound_us: 30_000_000,
                ..
            }
        ),
        "{late}"
    );
    fs::remove_file(status_document(&scratch)).unwrap();
    let absent = check(&config, &repair, Some(&kept)).unwrap_err();
    assert_eq!(
        absent.to_string(),
        format!(
            "refused: `--prior` takes the copy of the directory that the running loop holds while it refuses its \
             directory file, and the status document {} is absent",
            status_document(&scratch).display()
        )
    );
}

fn third_host(directory: &mut Value) {
    directory["hosts"].as_array_mut().unwrap().push(json!({
        "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 0, "state": "active"
    }));
    for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
        let key = json!({ "host": 13, "key": digit.repeat(64) });
        directory[list].as_array_mut().unwrap().push(key);
    }
}

fn without(directory: &mut Value, host: u64) {
    for list in ["hosts", "report_keys", "request_keys"] {
        let rows = directory[list].as_array_mut().unwrap();
        rows.retain(|row| row["host"] != json!(host));
    }
}

const UNCOMPARED: Words = Words {
    prior: None,
    retire: Vec::new(),
    lost: Vec::new(),
    uncompared: true,
};

fn unkept(refused: &Refused) -> &[Unkept] {
    match refused {
        Refused::Unkept { unkept, .. } => unkept,
        other => panic!("{other}"),
    }
}

#[test]
fn under_uncompared_each_host_the_error_does_not_name_keeps_its_row_and_no_host_leaves_the_listing()
{
    let scratch = Scratch::new("check-uncompared-rows");
    let config = scratch.config(|_| {});
    let host = |number| Host::new(number).unwrap();
    let failing = scratch.directory(|d| {
        third_host(d);
        d["version"] = json!(6);
        d["hosts"][2]["instance"] = json!("i-0000000000000000b");
    });
    let fix = |edit: &dyn Fn(&mut Value)| {
        let next = candidate(&scratch, |d| {
            third_host(d);
            d["version"] = json!(7);
            edit(d);
        });
        super::check(&config, &next, &UNCOMPARED)
    };
    let control = fix(&|_| {}).unwrap();
    assert!(
        matches!(&control.change, Change::Uncompared { fails, .. } if fails.contains("DuplicateInstance(Host(13))")),
        "{control}"
    );
    let swapped = fix(&|d| {
        d["hosts"][0]["instance"] = json!("i-0000000000000000d");
        d["hosts"][2]["instance"] = json!("i-0000000000000000b");
    })
    .unwrap_err();
    assert_eq!(
        unkept(&swapped),
        [Unkept::Changed(host(11), vec!["instance"])]
    );
    assert_eq!(
        swapped.to_string(),
        format!(
            "refused: under `--uncompared` a candidate keeps every host and every shard that directory file {} \
             lists, with its row and its keys, and the file's `zone_hold` and `host_roles_max`, and changes only \
             what the file's error names; it changes the instance of host 11; the error reads: refused: DuplicateInstance(Host(13)): host 13 names the instance of a \
             lower-numbered host",
            failing.display()
        )
    );
    let rows: [(Edit<'_>, Unkept); 6] = [
        (&|d| without(d, 13), Unkept::Left(host(13))),
        (
            &|d| {
                d["hosts"][2]["instance"] = json!("i-0000000000000000b");
                without(d, 11);
            },
            Unkept::Left(host(11)),
        ),
        (
            &|d| d["hosts"][1]["state"] = json!("draining"),
            Unkept::Changed(host(12), vec!["state"]),
        ),
        (
            &|d| {
                d["hosts"][1]["partition"] = json!(7);
                d["hosts"][1]["color"] = json!(3);
            },
            Unkept::Changed(host(12), vec!["partition", "color"]),
        ),
        (
            &|d| d["report_keys"][1]["key"] = json!(NEW_KEY),
            Unkept::Changed(host(12), vec!["report key"]),
        ),
        (
            &|d| {
                let fourth = json!({
                    "host": 14, "instance": "i-0000000000000000e", "zone": 1, "partition": 4, "color": 0,
                    "state": "active"
                });
                d["hosts"].as_array_mut().unwrap().push(fourth);
                for (list, digit) in [("report_keys", "5"), ("request_keys", "6")] {
                    let key = json!({ "host": 14, "key": digit.repeat(64) });
                    d[list].as_array_mut().unwrap().push(key);
                }
            },
            Unkept::Added(host(14)),
        ),
    ];
    for (edit, expected) in rows {
        let refused = fix(edit).unwrap_err();
        assert_eq!(unkept(&refused), [expected]);
    }
    scratch.directory(|d| {
        third_host(d);
        d["version"] = json!(6);
        let twice = d["hosts"][2].clone();
        d["hosts"].as_array_mut().unwrap().push(twice);
    });
    let once = fix(&|_| {}).unwrap();
    assert!(
        matches!(&once.change, Change::Uncompared { fails, .. } if fails.contains("DuplicateHost(Host(13))")),
        "{once}"
    );
    let neither = fix(&|d| without(d, 13)).unwrap_err();
    assert_eq!(unkept(&neither), [Unkept::Left(host(13))]);
}

#[test]
fn under_uncompared_a_candidate_keeps_each_shard_and_the_zone_s_two_values() {
    let scratch = Scratch::new("check-uncompared-shards");
    let config = scratch.config(|_| {});
    let shard = |number| Shard::new(number).unwrap();
    let fix = |edit: &dyn Fn(&mut Value)| {
        let next = candidate(&scratch, |d| {
            d["version"] = json!(7);
            edit(d);
        });
        super::check(&config, &next, &UNCOMPARED)
    };
    let leave = |d: &mut Value, number: u32| {
        let shards = d["shards"].as_array_mut().unwrap();
        shards.retain(|row| row["shard"] != json!(number));
    };
    let failing = scratch.directory(|d| {
        d["version"] = json!(6);
        let twice = d["shards"][1].clone();
        d["shards"].as_array_mut().unwrap().push(twice);
    });
    let once = fix(&|_| {}).unwrap();
    assert!(
        matches!(&once.change, Change::Uncompared { fails, .. } if fails.contains("DuplicateShard(Shard(2))")),
        "{once}"
    );
    let neither = fix(&|d| leave(d, 2)).unwrap_err();
    assert_eq!(unkept(&neither), [Unkept::ShardLeft(shard(2))]);
    assert_eq!(
        neither.to_string(),
        format!(
            "refused: under `--uncompared` a candidate keeps every host and every shard that directory file {} \
             lists, with its row and its keys, and the file's `zone_hold` and `host_roles_max`, and changes only \
             what the file's error names; it leaves out shard 2; the error reads: refused: \
             DuplicateShard(Shard(2)): shard 2 is listed more than once",
            failing.display()
        )
    );
    fix(&|d| d["shards"][1]["layout"]["units"] = json!(128))
        .expect("a repair writes the row of the shard that the error names");
    let beside: [(Edit<'_>, &str, Unkept); 5] = [
        (
            &|d| leave(d, 1),
            "it leaves out shard 1",
            Unkept::ShardLeft(shard(1)),
        ),
        (
            &|d| {
                let mut third = d["shards"][0].clone();
                third["shard"] = json!(3);
                d["shards"].as_array_mut().unwrap().push(third);
            },
            "it adds shard 3",
            Unkept::ShardAdded(shard(3)),
        ),
        (
            &|d| d["shards"][0]["layout"]["units"] = json!(128),
            "it changes the units of shard 1",
            Unkept::ShardChanged(shard(1), vec!["units"]),
        ),
        (
            &|d| d["zone_hold"] = json!(true),
            "it changes zone_hold",
            Unkept::Value("zone_hold"),
        ),
        (
            &|d| d["host_roles_max"] = json!(1),
            "it changes host_roles_max",
            Unkept::Value("host_roles_max"),
        ),
    ];
    for (edit, words, expected) in beside {
        let refused = fix(edit).unwrap_err();
        assert_eq!(unkept(&refused), [expected]);
        assert!(
            refused
                .to_string()
                .contains(&format!("names; {words}; the error")),
            "{refused}"
        );
    }
    scratch.directory(|d| {
        d["version"] = json!(6);
        d["host_roles_max"] = json!(0);
    });
    fix(&|_| {}).expect("a repair writes the value that the error names");
    let further = fix(&|d| {
        leave(d, 1);
        leave(d, 2);
    });
    let both = [1, 2].map(|number| Unkept::ShardLeft(shard(number)));
    assert_eq!(unkept(&further.unwrap_err()), both);
}

fn disk(host: u64, volume: &str, reach: &str, units: u64) -> Value {
    json!({ "host": host, "volume": volume, "reach": reach, "units": units })
}

/// Hosts 11, 12 and 13 with one disk each, at format 3.
fn with_disks(directory: &mut Value) {
    third_host(directory);
    directory["format"] = json!(3);
    directory["disks"] = json!([
        disk(11, "vol-0a", "instance", 8),
        disk(12, "vol-0b", "attached", 9),
        disk(13, "vol-0c", "instance", 10),
    ]);
}

fn keyless(directory: &mut Value) {
    directory["format"] = json!(2);
    directory.as_object_mut().unwrap().remove("disks");
}

/// Over a file whose error names host 13 by its instance, a repair sets that instance right and changes no row of
/// `disks`, host 13's own among them, and no key of another host.
#[test]
fn under_uncompared_a_repair_of_an_instance_keeps_every_disk_s_row_and_the_keys_beside_it() {
    let scratch = Scratch::new("check-uncompared-disks");
    let config = scratch.config(|_| {});
    let volume = |name| VolumeId::new(name).unwrap();
    let failing = scratch.directory(|d| {
        with_disks(d);
        d["version"] = json!(6);
        d["hosts"][2]["instance"] = json!("i-0000000000000000b");
    });
    let fix = |edit: &dyn Fn(&mut Value)| {
        let next = candidate(&scratch, |d| {
            with_disks(d);
            d["version"] = json!(7);
            edit(d);
        });
        super::check(&config, &next, &UNCOMPARED)
    };
    let right = fix(&|_| {}).unwrap();
    assert!(
        matches!(&right.change, Change::Uncompared { fails, .. } if fails.contains("DuplicateInstance(Host(13))")),
        "{right}"
    );
    let beside: [(Edit<'_>, &str, Unkept); 6] = [
        (
            &|d| d["disks"][0]["host"] = json!(12),
            "it changes the host of disk vol-0a",
            Unkept::DiskChanged(volume("vol-0a"), vec!["host"]),
        ),
        (
            &|d| d["disks"][2]["host"] = json!(11),
            "it changes the host of disk vol-0c",
            Unkept::DiskChanged(volume("vol-0c"), vec!["host"]),
        ),
        (
            &|d| d["disks"][1] = disk(12, "vol-0b", "instance", 90),
            "it changes the reach, units of disk vol-0b",
            Unkept::DiskChanged(volume("vol-0b"), vec!["reach", "units"]),
        ),
        (
            &|d| drop(d["disks"].as_array_mut().unwrap().remove(1)),
            "it leaves out disk vol-0b",
            Unkept::DiskLeft(volume("vol-0b")),
        ),
        (
            &|d| {
                let fourth = disk(13, "vol-0d", "instance", 11);
                d["disks"].as_array_mut().unwrap().push(fourth);
            },
            "it adds disk vol-0d",
            Unkept::DiskAdded(volume("vol-0d")),
        ),
        (
            &|d| d["request_keys"][1]["key"] = json!(NEW_KEY),
            "it changes the request key of host 12",
            Unkept::Changed(Host::new(12).unwrap(), vec!["request key"]),
        ),
    ];
    for (edit, words, expected) in beside {
        let refused = fix(edit).unwrap_err();
        assert_eq!(unkept(&refused), [expected]);
        assert_eq!(
            refused.to_string(),
            format!(
                "refused: under `--uncompared` a candidate keeps every host and every shard that directory file {} \
                 lists, with its row and its keys, and the file's `zone_hold` and `host_roles_max`, and changes only \
                 what the file's error names; {words}; the error reads: refused: DuplicateInstance(Host(13)): host \
                 13 names the instance of a lower-numbered host",
                failing.display()
            )
        );
    }
}

/// A repair of an error of `disks` takes rows away and changes, moves and adds none: rows of the host that the error
/// names, or behind `DuplicateDisk` each row of each volume that the file lists twice, of which none stays, and no row
/// of a volume listed once. A list longer than the bound leaves whole: a cut to the bound is refused. A list under
/// format 2 leaves with its key at that format: a candidate of format 3 is refused, with the list, with an empty one,
/// and over a file whose rows do not read.
#[test]
fn under_uncompared_an_error_of_a_disk_or_of_the_list_lets_rows_leave_and_no_row_change() {
    let scratch = Scratch::new("check-uncompared-disk-errors");
    let config = scratch.config(|_| {});
    let volume = |name| VolumeId::new(name).unwrap();
    let listed = |d: &mut Value, version: u64, edit: Edit<'_>| {
        with_disks(d);
        d["version"] = json!(version);
        edit(d);
    };
    let moved = Unkept::DiskChanged(volume("vol-0a"), vec!["host"]);
    let many = |d: &mut Value, count: u64| {
        let rows = (1..=count).map(|at| disk(11, &format!("vol-{at:08x}"), "instance", 1));
        d["disks"] = json!(rows.collect::<Vec<_>>());
    };
    let take = |d: &mut Value, at: usize| drop(d["disks"].as_array_mut().unwrap().remove(at));
    let add = |d: &mut Value, row: Value| d["disks"].as_array_mut().unwrap().push(row);
    let kept = Unkept::DiskKept(volume("vol-0a"));
    let raised = Unkept::Value("format");
    // Each row: the failing file, its error, a repair of it, and another candidate with what it does beside a repair.
    let errors: [(Edit<'_>, &str, Edit<'_>, Edit<'_>, Vec<Unkept>); 17] = [
        (
            &|d| d["disks"][2]["host"] = json!(14),
            "UnlistedDisk(Host(14))",
            &|d| take(d, 2),
            &|d| d["disks"][0]["host"] = json!(13),
            vec![
                moved.clone(),
                Unkept::DiskChanged(volume("vol-0c"), vec!["host"]),
            ],
        ),
        (
            &|d| d["disks"][2]["host"] = json!(14),
            "UnlistedDisk(Host(14))",
            &|d| take(d, 2),
            &|d| {
                take(d, 2);
                d["hosts"].as_array_mut().unwrap().push(json!({
                    "host": 14, "instance": "i-0000000000000000e", "zone": 1, "partition": 4, "color": 0,
                    "state": "active"
                }));
                for (list, digit) in [("report_keys", "5"), ("request_keys", "6")] {
                    let key = json!({ "host": 14, "key": digit.repeat(64) });
                    d[list].as_array_mut().unwrap().push(key);
                }
            },
            vec![Unkept::Added(Host::new(14).unwrap())],
        ),
        (
            &|d| d["disks"][1]["volume"] = json!("vol-0a"),
            "DuplicateDisk(Host(12))",
            &|d| drop(d["disks"].as_array_mut().unwrap().drain(..2)),
            &|d| {
                drop(d["disks"].as_array_mut().unwrap().drain(..2));
                d["hosts"][1]["instance"] = json!("i-0000000000000000f");
            },
            vec![Unkept::Changed(Host::new(12).unwrap(), vec!["instance"])],
        ),
        (
            &|d| d["disks"][1]["volume"] = json!("vol-0a"),
            "DuplicateDisk(Host(12))",
            &|d| drop(d["disks"].as_array_mut().unwrap().drain(..2)),
            &|d| {
                d["disks"][0]["volume"] = json!("vol-0b");
                d["disks"][1]["volume"] = json!("vol-0a");
            },
            vec![kept.clone(), Unkept::DiskAdded(volume("vol-0b"))],
        ),
        (
            &|d| d["disks"][1]["volume"] = json!("vol-0a"),
            "DuplicateDisk(Host(12))",
            &|d| drop(d["disks"].as_array_mut().unwrap().drain(..2)),
            &|d| take(d, 1),
            vec![kept.clone()],
        ),
        (
            &|d| {
                add(d, disk(12, "vol-0a", "attached", 9));
                add(d, disk(13, "vol-0d", "instance", 11));
                add(d, disk(11, "vol-0d", "instance", 11));
            },
            "DuplicateDisk(Host(12))",
            &|d| take(d, 0),
            &|d| drop(d["disks"].as_array_mut().unwrap().drain(..2)),
            vec![Unkept::DiskLeft(volume("vol-0b"))],
        ),
        (
            &|d| d["disks"][1] = disk(11, "vol-0a", "instance", 8),
            "DuplicateDisk(Host(11))",
            &|d| drop(d["disks"].as_array_mut().unwrap().drain(..2)),
            &|d| take(d, 1),
            vec![kept.clone()],
        ),
        (
            &|d| d["disks"][1]["reach"] = json!("shared"),
            "SharedDisk(Host(12))",
            &|d| take(d, 1),
            &|d| {
                d["disks"][0]["host"] = json!(12);
                take(d, 1);
            },
            vec![moved],
        ),
        (
            &|d| {
                d["disks"][1]["units"] = json!(0);
                add(d, disk(12, "vol-0d", "attached", 11));
            },
            "EmptyDisk(Host(12))",
            &|d| take(d, 1),
            &|d| {
                take(d, 1);
                add(d, disk(13, "vol-0d", "attached", 11));
            },
            vec![Unkept::DiskChanged(volume("vol-0d"), vec!["host"])],
        ),
        (
            &|d| {
                d["disks"][1]["units"] = json!(0);
                add(d, disk(12, "vol-0d", "attached", 11));
            },
            "EmptyDisk(Host(12))",
            &|d| {
                take(d, 1);
                add(d, disk(12, "vol-0d", "attached", 11));
            },
            &|d| add(d, disk(12, "vol-0d", "instance", 12)),
            vec![
                Unkept::DiskChanged(volume("vol-0b"), vec!["units"]),
                Unkept::DiskChanged(volume("vol-0d"), vec!["reach", "units"]),
            ],
        ),
        (
            &|d| d["disks"][1]["units"] = json!(0),
            "EmptyDisk(Host(12))",
            &|d| take(d, 1),
            &|d| {
                take(d, 1);
                add(d, disk(12, "vol-0d", "attached", 11));
            },
            vec![Unkept::DiskAdded(volume("vol-0d"))],
        ),
        (
            &|d| {
                d["disks"][0]["units"] = json!(0);
                d["disks"][2]["host"] = json!(14);
            },
            "EmptyDisk(Host(11))",
            &|d| d["disks"] = json!([]),
            &|d| {
                take(d, 2);
                take(d, 0);
            },
            vec![Unkept::DiskLeft(volume("vol-0c"))],
        ),
        (
            &|d| d["format"] = json!(2),
            "`disks` in a file of format 2",
            &keyless,
            &|_| {},
            vec![raised.clone()],
        ),
        (
            &|d| d["format"] = json!(2),
            "`disks` in a file of format 2",
            &keyless,
            &|d| d["disks"] = json!([]),
            vec![raised.clone()],
        ),
        (
            &|d| {
                d["format"] = json!(2);
                d["disks"][0]["volume"] = json!("vol-");
            },
            "`disks` in a file of format 2",
            &keyless,
            &|_| {},
            vec![raised.clone()],
        ),
        (
            &|d| {
                many(d, 4097);
                d["format"] = json!(2);
            },
            "`disks` in a file of format 2",
            &keyless,
            &|d| many(d, 4096),
            vec![Unkept::DiskLeft(volume("vol-00001001")), raised],
        ),
        (
            &|d| many(d, 4097),
            "TooManyDisks",
            &|d| d["disks"] = json!([]),
            &|d| many(d, 4096),
            vec![Unkept::DiskLeft(volume("vol-00001001"))],
        ),
    ];
    for (fault, error, repair, further, expected) in errors {
        scratch.directory(|d| listed(d, 6, fault));
        let fix = |edit| {
            let next = candidate(&scratch, |d| listed(d, 7, edit));
            super::check(&config, &next, &UNCOMPARED)
        };
        let right = fix(repair).unwrap();
        assert!(
            matches!(&right.change, Change::Uncompared { fails, .. } if fails.contains(error)),
            "{right}"
        );
        let refused = fix(further).unwrap_err();
        assert_eq!(unkept(&refused), expected);
        let words = refused.to_string();
        let keeps = words.contains("; it keeps disk vol-0a, listed twice; ");
        assert_eq!(keeps, expected.contains(&kept), "{words}");
    }
}

/// The whole list may leave behind every error of `disks`, whichever host the error names, and behind no error of
/// another part. There each row of the file keeps a row of its own, so one row stands for no second one of its volume.
/// A list whose disks fail because the file is another zone's leaves behind no candidate of the configured zone; where
/// the file fails on its zone alone, that candidate is the repair.
#[test]
fn under_uncompared_the_whole_list_leaves_behind_each_error_of_disks_and_no_row_leaves_behind_another()
 {
    let scratch = Scratch::new("check-uncompared-whole-list");
    let config = scratch.config(|_| {});
    let fix = |fault: Edit<'_>, repair: Edit<'_>| {
        scratch.directory(|d| {
            with_disks(d);
            fault(d);
        });
        let next = candidate(&scratch, |d| {
            with_disks(d);
            d["version"] = json!(6);
            repair(d);
        });
        super::check(&config, &next, &UNCOMPARED)
    };
    let errors: [(Edit<'_>, &str); 7] = [
        (
            &|d| d["disks"][0]["host"] = json!(14),
            "UnlistedDisk(Host(14))",
        ),
        (
            &|d| d["disks"][0]["reach"] = json!("shared"),
            "SharedDisk(Host(11))",
        ),
        (
            &|d| d["disks"][0]["units"] = json!(0),
            "EmptyDisk(Host(11))",
        ),
        (
            &|d| d["disks"][1]["volume"] = json!("vol-0a"),
            "DuplicateDisk(Host(12))",
        ),
        (
            &|d| {
                let rows = (1..=4097).map(|at| disk(11, &format!("vol-{at:08x}"), "instance", 1));
                d["disks"] = json!(rows.collect::<Vec<_>>());
            },
            "TooManyDisks",
        ),
        (&|d| d["format"] = json!(2), "`disks` in a file of format 2"),
        (
            &|d| d["hosts"][2]["zone"] = json!(2),
            "ForeignDisk(Host(13))",
        ),
    ];
    for (fault, error) in errors {
        let out = |d: &mut Value| {
            if error.starts_with("ForeignDisk") {
                d["hosts"][2]["zone"] = json!(2);
            }
            d["disks"] = json!([]);
            if error.ends_with("format 2") {
                keyless(d);
            }
        };
        let right = fix(fault, &out).unwrap();
        assert!(
            matches!(&right.change, Change::Uncompared { fails, .. } if fails.contains(error)),
            "{right}"
        );
    }

    let left = |name| Unkept::DiskLeft(VolumeId::new(name).unwrap());
    let instance = |d: &mut Value| d["hosts"][2]["instance"] = json!("i-0000000000000000b");
    let whole = fix(&instance, &|d| d["disks"] = json!([])).unwrap_err();
    assert_eq!(unkept(&whole), ["vol-0a", "vol-0b", "vol-0c"].map(left));
    let twice = |d: &mut Value| {
        instance(d);
        d["disks"][1] = disk(11, "vol-0a", "instance", 8);
    };
    let one = fix(&twice, &|d| {
        drop(d["disks"].as_array_mut().unwrap().remove(1));
    });
    assert_eq!(unkept(&one.unwrap_err()), [left("vol-0a")]);

    let of_zone_2 = |d: &mut Value| d["zone"] = json!(2);
    let out = |d: &mut Value| d["disks"] = json!([]);
    let foreign = fix(&of_zone_2, &out).unwrap_err();
    assert!(foreign.to_string().contains("ForeignDisk"), "{foreign}");
    assert_eq!(unkept(&foreign), [Unkept::Value("zone")]);
    let zone_alone = |d: &mut Value| {
        of_zone_2(d);
        out(d);
    };
    let right = fix(&zone_alone, &out).unwrap();
    assert!(
        matches!(&right.change, Change::Uncompared { fails, .. } if fails == "zone 2, the configuration's zone is 1"),
        "{right}"
    );
}

#[test]
fn a_repair_at_or_below_the_version_of_the_file_it_replaces_is_refused_under_both_words() {
    let scratch = Scratch::new("check-repair-version");
    let config = scratch.config(|_| {});
    let kept = written(&scratch, "kept.json", |d| d["version"] = json!(4));
    let configured = scratch.directory(|d| {
        d["version"] = json!(6);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    refusing(&scratch, &kept);
    let over_kept = |version: u64| {
        let repair = candidate(&scratch, |d| d["version"] = json!(version));
        check(&config, &repair, Some(&kept))
    };
    for version in [5, 6] {
        let refused = over_kept(version).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!(
                "refused: it has version {version}, and a repair takes a version above 6, the version of \
                 directory file {}, which it replaces",
                configured.display()
            )
        );
    }
    assert!(over_kept(7).is_ok());
    scratch.directory(|d| {
        d["version"] = json!(6);
        d["hosts"][1]["instance"] = json!("i-0000000000000000b");
    });
    let uncompared = |version: u64| {
        let repair = candidate(&scratch, |d| d["version"] = json!(version));
        super::check(&config, &repair, &UNCOMPARED)
    };
    for version in [3, 6] {
        let refused = uncompared(version).unwrap_err();
        assert!(
            matches!(refused, Refused::Version { stood: 6, version: read, .. } if read == version),
            "{refused}"
        );
    }
    assert!(uncompared(7).is_ok());
}

#[test]
fn a_prior_whose_bytes_have_another_digest_than_the_recorded_one_is_refused() {
    let scratch = Scratch::new("check-prior-digest");
    let config = scratch.config(|_| {});
    let kept = written(&scratch, "kept.json", |d| d["version"] = json!(4));
    let record = recorded(&kept);
    scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    let repair = candidate(&scratch, |d| d["version"] = json!(6));
    refusing(&scratch, &kept);
    let words = Words {
        prior: Some(record.clone()),
        ..Words::default()
    };
    assert!(super::check(&config, &repair, &words).is_ok());
    written(&scratch, "kept.json", |d| {
        d["version"] = json!(4);
        d["hosts"][1]["state"] = json!("retired");
    });
    let refused = super::check(&config, &repair, &words).unwrap_err();
    assert!(
        matches!(&refused, Refused::PriorDigest { asked, read, .. } if *asked == record.sha256 && read != asked),
        "{refused}"
    );
}

#[test]
fn a_first_or_uncompared_candidate_that_lists_no_shard_is_refused_where_a_start_refuses_it() {
    let scratch = Scratch::new("check-start");
    let empty = |directory: &mut Value| directory["shards"] = json!([]);
    for capped in [false, true] {
        let config = scratch.config(|config| {
            if capped {
                config["population_cap"] = json!(1);
            }
        });
        let next = candidate(&scratch, empty);
        let configured = scratch.path().join("directory.json");
        let uncompared = Words {
            uncompared: true,
            ..Words::default()
        };
        fs::remove_file(&configured).unwrap();
        let first = super::check(&config, &next, &Words::default());
        scratch.write("directory.json", "{}");
        let over_failed = super::check(&config, &next, &uncompared);
        for (name, checked) in [("first", first), ("uncompared", over_failed)] {
            match capped {
                true => assert!(checked.is_ok(), "{name}: {:?}", checked.err()),
                false => assert!(matches!(checked, Err(Refused::Start)), "{name}"),
            }
        }
        scratch.directory(|_| {});
        let loaded = crate::config::load(&config).map(drop);
        let edited = scratch.directory(empty);
        assert!(edited.exists());
        let started = crate::config::load(&config)
            .map(drop)
            .map_err(|error| error.to_string());
        assert!(loaded.is_ok());
        match capped {
            true => assert_eq!(started, Ok(())),
            false => assert_eq!(
                started,
                Err("zone configuration refused: Zero(PopulationCap): `population_cap` must be above 0".to_owned())
            ),
        }
        let succeeds = candidate(&scratch, |directory| {
            empty(directory);
            directory["version"] = json!(2);
        });
        scratch.directory(|_| {});
        assert!(
            check(&config, &succeeds, None).is_ok(),
            "a tick admits a listing with no shard"
        );
    }
}

#[test]
fn a_configured_path_with_no_parent_or_no_file_name_is_no_first_file() {
    let scratch = Scratch::new("check-parent");
    let first = candidate(&scratch, |_| {});
    let uncompared = |directory: PathBuf| {
        let config = scratch.config(|config| config["directory"] = json!(directory));
        let refused = check(&config, &first, None).unwrap_err();
        assert!(
            matches!(refused, Refused::Uncompared(..)),
            "{}: {refused}",
            directory.display()
        );
    };
    uncompared(scratch.path().join("absent").join("directory.json"));
    std::os::unix::fs::symlink(scratch.path().join("gone"), scratch.path().join("link")).unwrap();
    uncompared(scratch.path().join("link").join("directory.json"));
    uncompared(PathBuf::from(format!(
        "{}/first.json/",
        scratch.path().display()
    )));
    uncompared(scratch.path().join("first.json").join("."));
    let config = scratch.config(|config| {
        config["directory"] = json!(scratch.path().join("first.json"));
    });
    assert!(matches!(
        check(&config, &first, None).unwrap().change,
        Change::First(_)
    ));
}

#[test]
fn a_configured_file_placed_in_the_state_directory_is_refused_by_the_start_s_own_line() {
    let scratch = Scratch::new("check-in-state");
    let state = scratch.path().join("state");
    let first = candidate(&scratch, |_| {});
    let config = scratch.config(|config| {
        config["directory"] = json!(state.join("directory.json"));
    });
    assert!(matches!(
        check(&config, &first, None),
        Err(Refused::Uncompared(..))
    ));
    fs::create_dir(&state).unwrap();
    let refused = check(&config, &first, None).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "configuration field \"directory\": its file stands in the state directory {} or is reached through it, \
             which the service writes",
            state.display()
        )
    );
    std::os::unix::fs::symlink(&state, scratch.path().join("alias")).unwrap();
    let config = scratch.config(|config| {
        config["directory"] = json!(scratch.path().join("alias").join("directory.json"));
    });
    assert!(matches!(
        check(&config, &first, None),
        Err(Refused::Config(crate::config::ConfigError::InState(..)))
    ));
    fs::create_dir(state.join("sub")).unwrap();
    fs::create_dir(scratch.path().join("outside")).unwrap();
    std::os::unix::fs::symlink(scratch.path().join("outside"), state.join("link")).unwrap();
    for through in [state.join("sub"), state.join("link")] {
        let config = scratch.config(|config| {
            config["directory"] = json!(through.join("directory.json"));
        });
        assert!(
            matches!(
                check(&config, &first, None),
                Err(Refused::Config(crate::config::ConfigError::InState(..)))
            ),
            "{}",
            through.display()
        );
    }
    let config = scratch.config(|_| {});
    fs::remove_file(scratch.path().join("directory.json")).unwrap();
    assert!(check(&config, &first, None).is_ok());
}

/// The candidate is read ahead of the compared file: where each fails a check of its own, the refusal is the
/// candidate's.
#[test]
fn a_candidate_that_fails_a_check_is_refused_ahead_of_a_compared_file_that_fails_one() {
    let scratch = Scratch::new("check-both");
    let config = scratch.config(|_| {});
    scratch.write("directory.json", "{}");
    let next = candidate(&scratch, |directory| directory["format"] = json!(1));
    let refused = check(&config, &next, None).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "failed a check of the directory file: format 1, expected 2 or 3"
    );
}

/// A `--prior` that names no file is the compared file all the same: the refusal names it and its read's error,
/// over a configured directory file that the candidate succeeds.
#[test]
fn a_prior_that_can_not_be_read_leaves_the_candidate_uncompared_and_is_the_file_named() {
    let scratch = Scratch::new("check-prior-unread");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |d| d["version"] = json!(2));
    let missing = scratch.path().join("kept.json");
    let refused = check(&config, &next, Some(&missing)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "uncompared: it passes the directory file's checks, and directory file {} fails one: No such file or \
             directory (os error 2)",
            missing.display()
        )
    );
}

/// The count is the candidate's own: over a compared file of one disk the line reads the two the candidate lists.
#[test]
fn a_candidate_that_lists_disks_reads_their_count_ahead_of_its_changes() {
    let scratch = Scratch::new("check-disks");
    let config = scratch.config(|_| {});
    let disk = |host: u64, volume: &str| json!({ "host": host, "volume": volume, "reach": "instance", "units": 8 });
    let list = |version: u64, disks: Value| {
        move |directory: &mut Value| {
            directory["format"] = json!(3);
            directory["version"] = json!(version);
            directory["disks"] = disks;
        }
    };
    let compared = scratch.directory(list(4, json!([disk(11, "vol-0a")])));
    let opens = format!(
        "zone 1; disks listed: 2; a loop that last admitted directory file {} admits it: ",
        compared.display()
    );
    let two = json!([disk(11, "vol-0a"), disk(12, "vol-0b")]);
    let next = candidate(&scratch, list(5, two));
    let added = check(&config, &next, None).unwrap();
    assert_eq!(
        added.to_string(),
        format!(
            "{opens}version 4 -> 5; disk vol-0b added, host 12, reach instance, units 8; \
             2 of at most 4096 hosts listed"
        )
    );
    refusing(&scratch, &next);
    let repeated = check(&config, &next, Some(&next)).unwrap();
    assert_eq!(repeated.change, Change::Repeats(5));
    assert!(
        repeated
            .to_string()
            .starts_with("zone 1; disks listed: 2; ")
    );
    let earlier = candidate(&scratch, |directory| directory["version"] = json!(6));
    let without = check(&config, &earlier, None).unwrap();
    assert_eq!(
        without.to_string(),
        format!(
            "zone 1; a loop that last admitted directory file {} admits it: version 4 -> 6; disk vol-0a removed; 2 \
             of at most 4096 hosts listed",
            compared.display()
        )
    );
    let unlisted = candidate(&scratch, list(5, json!([disk(13, "vol-0a")])));
    assert_eq!(
        check(&config, &unlisted, None).unwrap_err().to_string(),
        "failed a check of the directory file: refused: UnlistedDisk(Host(13)): a disk names host 13, which `hosts` \
         does not list"
    );
}
