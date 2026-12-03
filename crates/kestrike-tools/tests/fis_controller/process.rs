use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use kestrike_tools::json::{self, Value};

use crate::fis_support::process::{Fixture, Ran, Run, volume};
use crate::fis_support::role_aws::{object, string};
use crate::fis_support::{VOLUME, value};

fn volumes(described: Vec<Value>) -> Value {
    object(vec![("volumes", Value::Array(described))])
}

fn both() -> Run<'static> {
    Run {
        profile: Some("fis-read-latency fis-pause"),
        campaign: true,
        ..Run::default()
    }
}

fn rejected(fixture: &Fixture, ran: &Ran, part: &str) {
    assert_eq!(ran.code, Some(2), "{}", ran.out());
    assert!(ran.out().contains(part), "{part}: {}", ran.out());
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "nothing was described or injected"
    );
}

fn verdict(ran: &Ran) -> (Option<i32>, String) {
    let verdict = match ran.get("verdict") {
        Some(Value::String(text)) => text.to_string(),
        other => format!("{other:?}"),
    };
    (ran.code, verdict)
}

fn held() -> (Option<i32>, String) {
    (Some(0), "HELD".to_owned())
}

fn profiles_with(change: impl FnOnce(&mut Value)) -> Value {
    let mut manifest = crate::fis_support::profiles();
    change(&mut manifest);
    manifest
}

fn profile_mut<'a>(manifest: &'a mut Value, name: &str) -> &'a mut json::Object {
    let Value::Object(top) = manifest else {
        panic!("the profiles file is an object");
    };
    let Some(Value::Object(profiles)) = top.get_mut("profiles") else {
        panic!("the profiles file holds profiles");
    };
    match profiles.get_mut(name) {
        Some(Value::Object(profile)) => profile,
        other => panic!("the profile {name} is an object, not {other:?}"),
    }
}

fn written(fixture: &Fixture, name: &str, document: &Value) -> std::path::PathBuf {
    let path = fixture.at(name);
    fs::write(&path, json::line(document)).expect("the file is written");
    path
}

fn set_operator(fixture: &mut Fixture, key: &str, changed: Value) {
    let Value::Object(members) = &mut fixture.operator else {
        panic!("the contract is an object");
    };
    members.insert(key, changed);
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_malformed_operator_contract_is_rejected_and_the_campaign_lists_unprovisioned_profiles() {
    let mut fixture = Fixture::new("malformed-contract");
    if let Value::Object(members) = &mut fixture.operator {
        members
            .remove("stop_alarms")
            .expect("the contract holds stop_alarms");
    }
    let ran = fixture.run_episode(Run::default());
    rejected(&fixture, &ran, "operator contract keys");
    set_operator(&mut fixture, "stop_alarms", Value::Array(Vec::new()));
    let ran = fixture.run_episode(Run {
        profile: Some("fis-pause"),
        campaign: true,
        ..Run::default()
    });
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    assert!(
        ran.out().contains("- fis-read-latency: unrun"),
        "{}",
        ran.out()
    );
    assert!(ran.out().contains("fis-pause: HELD"), "{}", ran.out());
    assert!(
        ran.out()
            .contains("the matrix credits only with every profile HELD; 6 unrun"),
        "{}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_platform_row_is_admitted_from_the_hardware_manifest_the_case_runs_under() {
    let mut fixture = Fixture::new("platform-row");
    let mut hardware = value(&fs::read_to_string(&fixture.hardware_manifest).expect("reads"));
    let rename = |rows: &mut Value| {
        if let Value::Object(members) = rows {
            let row = members.remove("x86_64-nitro-ebs").expect("the row stands");
            members.insert("override-row", row);
        }
    };
    if let Value::Object(top) = &mut hardware {
        rename(top.get_mut("platforms").expect("platforms"));
        if let Some(Value::Object(profiles)) = top.get_mut("profiles") {
            let names: Vec<String> = profiles.iter().map(|(name, _)| name.to_string()).collect();
            for name in names {
                if let Some(Value::Object(members)) = profiles.get_mut(&name) {
                    rename(members.get_mut("platforms").expect("a profile's platforms"));
                }
            }
        }
    }
    fs::write(&fixture.hardware_manifest, json::line(&hardware)).expect("written");
    let ran = fixture.run_episode(Run::default());
    rejected(
        &fixture,
        &ran,
        "no platform row 'x86_64-nitro-ebs'; name the host's row with KESTRIKE_HARDWARE_PLATFORM",
    );
    assert!(
        !fixture.at("lane-ran").exists(),
        "the refusal precedes every case"
    );
    let ran = fixture.run_episode(Run {
        environ: vec![(
            "KESTRIKE_HARDWARE_PLATFORM",
            Some(OsString::from("override-row")),
        )],
        ..Run::default()
    });
    assert_eq!(verdict(&ran), held(), "{}", ran.out());
    assert_eq!(
        fs::read_to_string(fixture.at("lane-holds-reservation")).expect("the lane looked"),
        "True",
        "the lane holds the host's reservation"
    );
    assert_eq!(
        fixture.logged("python3.log").first().map(String::as_str),
        Some("stand-in")
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_host_naming_no_platform_row_is_rejected_before_any_aws_call_or_case() {
    let mut fixture = Fixture::new("no-row");
    let rows = [
        (
            None,
            "no platform row named; name the host's row with KESTRIKE_HARDWARE_PLATFORM",
        ),
        (
            Some(OsString::from("no-such-row")),
            "no platform row 'no-such-row'; name the host's row with KESTRIKE_HARDWARE_PLATFORM",
        ),
    ];
    for (row, reason) in rows {
        let ran = fixture.run_episode(Run {
            environ: vec![("KESTRIKE_HARDWARE_PLATFORM", row)],
            ..Run::default()
        });
        rejected(&fixture, &ran, reason);
        assert!(
            !fixture.at("lane-ran").exists(),
            "the refusal precedes every case"
        );
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_campaign_starts_no_profile_after_one_that_left_custody_held() {
    let mut fixture = Fixture::new("campaign-held");
    fixture.plan(
        None,
        Some(object(vec![
            (
                "observe",
                Value::Array(vec![string("timeout"), string("restored")]),
            ),
            ("exit", Value::Integer(4u64.into())),
        ])),
    );
    let ran = fixture.run_episode(both());
    assert_eq!(ran.code, Some(4), "{}", ran.out());
    assert_eq!(
        fixture.count("fis start-experiment"),
        1,
        "no later profile was injected"
    );
    assert!(
        ran.out().contains("- fis-pause: unrun; custody is held"),
        "{}",
        ran.out()
    );
    assert!(
        ran.out()
            .contains("the matrix credits only with every profile HELD; 6 unrun"),
        "{}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_case_deadline_covers_every_controller_phase_and_an_effect_timeout_past_the_case_is_rejected()
{
    let mut fixture = Fixture::new("deadline");
    let ran = fixture.run_episode(Run::default());
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    let profile = crate::fis_support::profile("fis-read-latency");
    let ready = match crate::fis_support::member(&profile, &["ready_seconds"]) {
        Value::Integer(whole) => whole.to_string().parse::<u64>().expect("seconds"),
        other => panic!("whole seconds, not {other:?}"),
    };
    let effect = 2;
    let expected = ready + 1 + 5 * effect + 3 * 60 + 2 * 60 + 2 * (effect + 60) + 7 * 5;
    assert_eq!(
        fs::read_to_string(fixture.at("lane-deadline")).expect("the deadline was written"),
        expected.to_string()
    );
    set_operator(
        &mut fixture,
        "effect_timeout_seconds",
        Value::Integer(600u64.into()),
    );
    fixture.clear_calls();
    let ran = fixture.run_episode(Run::default());
    rejected(&fixture, &ran, "rejected input");
    assert!(
        ran.out().contains("effect_timeout_seconds"),
        "{}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_second_controller_on_the_host_exits_held_before_any_call() {
    let mut fixture = Fixture::new("second-controller");
    fs::create_dir(fixture.at("custody")).expect("the custody directory is made");
    let holder = fs::File::create(fixture.at("custody/fis.lock")).expect("the lock opens");
    holder.lock().expect("the lock is taken");
    let ran = fixture.run_episode(Run {
        keep_custody: true,
        ..Run::default()
    });
    assert_eq!(ran.code, Some(4), "{}", ran.out());
    assert!(
        ran.out()
            .contains("another sweep or FIS controller holds this host"),
        "{}",
        ran.out()
    );
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "nothing was described or injected"
    );
    drop(holder);
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_polling_interval_that_is_negative_or_not_finite_is_rejected_before_any_call() {
    let fixture = Fixture::new("poll-finite");
    for given in ["-1", "nan", "inf"] {
        fixture.clear_calls();
        let (custody, operator, artifacts) = (
            fixture.at("custody"),
            fixture.at("operator.json"),
            fixture.at("artifacts"),
        );
        let ran = fixture.run_own(&[
            "episode",
            "--custody",
            custody.to_str().expect("UTF-8"),
            "--profile",
            "fis-read-latency",
            "--operator",
            operator.to_str().expect("UTF-8"),
            "--poll",
            given,
            "--artifacts",
            artifacts.to_str().expect("UTF-8"),
        ]);
        assert_eq!(ran.code, Some(2), "{given}: {}", ran.out());
        assert!(
            ran.stderr.contains("finite duration"),
            "{given}: {}",
            ran.stderr
        );
        assert_eq!(ran.stdout, "", "{given}");
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_host_a_custody_marker_quarantines_runs_no_fis_profile() {
    let mut fixture = Fixture::new("custody-held");
    fs::create_dir(fixture.at("custody")).expect("the custody directory is made");
    let boot = kestrike_tools::hardware_host::boot_id(std::path::Path::new(
        kestrike_tools::hardware_host::BOOT_ID,
    ))
    .map_or(Value::Null, Value::String);
    let marker = object(vec![
        ("boot", boot),
        ("pgid", Value::Null),
        ("profile", string("spdk-volume")),
        ("role", string("owner")),
        ("episode", string("earlier")),
        ("custody", string("supervisor died by a signal")),
    ]);
    written(&fixture, "custody/supervisor-4242.json", &marker);
    for campaign in [false, true] {
        fixture.clear_calls();
        let ran = fixture.run_episode(Run {
            campaign,
            keep_custody: true,
            ..Run::default()
        });
        assert_eq!(ran.code, Some(4), "{}", ran.out());
        assert!(
            ran.out().contains("custody held on this host"),
            "{}",
            ran.out()
        );
        assert_eq!(
            fixture.calls(),
            Vec::<String>::new(),
            "nothing was described or injected"
        );
        assert!(!fixture.at("artifacts").exists(), "no case was spawned");
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_operator_whose_cleanup_after_a_signal_outlasts_the_kill_grace_is_rejected() {
    use kestrike_tools::fis_controller::{
        CLEANUP_PATH_WINDOWS, CLOSE_OUT_SECONDS, KILL_GRACE_SECONDS, close_seconds,
    };
    let mut fixture = Fixture::new("kill-grace");
    let checked_in = crate::fis_support::hardware_manifest();
    let profiles = crate::fis_support::profiles();
    let Value::Object(declared) = crate::fis_support::member(&profiles, &["profiles"]) else {
        panic!("the profiles are an object");
    };
    let close = declared
        .iter()
        .map(|(_, profile)| close_seconds(profile, &checked_in).expect("the close sums"))
        .fold(f64::MIN, f64::max);
    let windows = f64::from(CLEANUP_PATH_WINDOWS);
    let close_out = f64::from(CLOSE_OUT_SECONDS);
    let widest = |grace: f64| ((grace - close - close_out - 120.0) / windows - 60.0) as i64;
    let default = f64::from(KILL_GRACE_SECONDS);
    let narrow = close + close_out + windows * (2.0 + 60.0) + 120.0;
    let cases = [
        (widest(default), None, 0),
        (widest(default) + 1, None, 2),
        (widest(narrow), Some(narrow), 0),
        (widest(narrow) + 1, Some(narrow), 2),
        (widest(default), Some(narrow), 2),
    ];
    for (effect, grace, code) in cases {
        set_operator(
            &mut fixture,
            "effect_timeout_seconds",
            Value::Integer(u64::try_from(effect).expect("a positive effect").into()),
        );
        fixture.clear_calls();
        let extra = grace.map_or_else(Vec::new, |grace| {
            vec![
                OsString::from("--kill-grace-seconds"),
                OsString::from(kestrike_tools::python::repr_float(grace)),
            ]
        });
        let ran = fixture.run_episode(Run {
            aws_seconds: Some("60"),
            extra,
            ..Run::default()
        });
        assert_eq!(ran.code, Some(code), "{effect} {grace:?}: {}", ran.out());
        if code == 2 {
            rejected(&fixture, &ran, "kill grace");
        }
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_aws_call_limit_that_is_not_finite_is_rejected_before_any_call() {
    let fixture = Fixture::new("aws-finite");
    for given in ["nan", "-5", "inf"] {
        fixture.clear_calls();
        let (custody, operator, artifacts) = (
            fixture.at("custody"),
            fixture.at("operator.json"),
            fixture.at("artifacts"),
        );
        let ran = fixture.run_own(&[
            "episode",
            "--custody",
            custody.to_str().expect("UTF-8"),
            "--profile",
            "fis-read-latency",
            "--operator",
            operator.to_str().expect("UTF-8"),
            "--aws-seconds",
            given,
            "--artifacts",
            artifacts.to_str().expect("UTF-8"),
        ]);
        assert_eq!(ran.code, Some(2), "{given}: {}", ran.out());
        assert!(
            ran.stderr.contains("finite duration"),
            "{given}: {}",
            ran.stderr
        );
        assert_eq!(ran.stdout, "", "{given}");
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_symlink_planted_under_a_mark_s_name_is_refused_rather_than_followed() {
    let mut fixture = Fixture::new("mark-link");
    let target = fixture.at("elsewhere");
    fs::write(&target, "kept\n").expect("the target is written");
    fs::create_dir(fixture.at("artifacts")).expect("the artifacts directory is made");
    std::os::unix::fs::symlink(&target, fixture.at("artifacts/fis-e1.started"))
        .expect("the link is planted");
    let ran = fixture.run_episode(Run::default());
    assert_eq!(
        verdict(&ran),
        (Some(2), "INVALID".to_owned()),
        "{}",
        ran.out()
    );
    assert!(
        ran.text("first_failure").contains("is a symlink"),
        "{}",
        ran.out()
    );
    assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call == "fis create-experiment-template")
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_unwritable_custody_directory_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("custody-unwritable");
    use crate::fis_support::entry_rejections::{root, skipped};
    if let Some(line) = skipped(root()) {
        println!("{line}");
        return;
    }
    let custody = fixture.at("custody");
    fs::create_dir(&custody).expect("the custody directory is made");
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o500)).expect("the mode is set");
    let ran = fixture.run_episode(Run {
        keep_custody: true,
        ..Run::default()
    });
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    rejected(&fixture, &ran, "not writable");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_symlink_planted_under_the_receipt_s_name_is_refused_rather_than_followed() {
    let mut fixture = Fixture::new("receipt-link");
    let target = fixture.at("elsewhere-receipt");
    fs::write(&target, "kept\n").expect("the target is written");
    fs::create_dir(fixture.at("artifacts")).expect("the artifacts directory is made");
    std::os::unix::fs::symlink(
        &target,
        fixture.at("artifacts/fis-fis-read-latency-e1.json"),
    )
    .expect("the link is planted");
    let ran = fixture.run_episode(Run::default());
    rejected(&fixture, &ran, "receipt path");
    assert!(ran.out().contains("is a symlink"), "{}", ran.out());
    assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_symlink_planted_under_the_observer_log_s_name_is_refused_before_the_spawn() {
    let mut fixture = Fixture::new("observer-link");
    let target = fixture.at("elsewhere-log");
    fs::write(&target, "kept\n").expect("the target is written");
    fs::create_dir(fixture.at("observer")).expect("the observer directory is made");
    std::os::unix::fs::symlink(&target, fixture.at("observer/e1.jsonl"))
        .expect("the link is planted");
    let ran = fixture.run_episode(Run {
        keep_observer: true,
        ..Run::default()
    });
    rejected(&fixture, &ran, "observer log");
    assert!(ran.out().contains("is a symlink"), "{}", ran.out());
    assert_eq!(fs::read_to_string(&target).expect("reads"), "kept\n");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_campaign_naming_no_profile_under_a_contract_is_rejected_rather_than_green() {
    let mut fixture = Fixture::new("campaign-none");
    let ran = fixture.run_episode(Run {
        profile: Some(""),
        campaign: true,
        ..Run::default()
    });
    rejected(&fixture, &ran, "names no profile");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_episode_name_that_is_not_one_path_component_is_rejected() {
    let fixture = Fixture::new("episode-name");
    for name in ["../escape", "a/b", "/abs", ".hidden"] {
        let (custody, operator, artifacts) = (
            fixture.at("custody"),
            fixture.at("operator.json"),
            fixture.at("artifacts"),
        );
        let ran = fixture.run_own(&[
            "episode",
            "--custody",
            custody.to_str().expect("UTF-8"),
            "--profile",
            "fis-read-latency",
            "--operator",
            operator.to_str().expect("UTF-8"),
            "--episode",
            name,
            "--artifacts",
            artifacts.to_str().expect("UTF-8"),
        ]);
        assert_eq!(ran.code, Some(2), "{name}: {}", ran.out());
        assert!(
            ran.stderr.contains("episode name"),
            "{name}: {}",
            ran.stderr
        );
        assert_eq!(ran.stdout, "", "{name}");
        assert!(
            !fixture.at("artifacts").exists(),
            "nothing was written under the artifacts"
        );
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_episode_name_whose_template_tag_would_overflow_is_rejected_before_any_case_runs() {
    let mut fixture = Fixture::new("tag-overflow");
    let profiles = crate::fis_support::profiles();
    let Value::Object(declared) = crate::fis_support::member(&profiles, &["profiles"]) else {
        panic!("the profiles are an object");
    };
    let widest = declared
        .iter()
        .map(|(name, _)| name.len())
        .max()
        .expect("a profile");
    let room = (256 - 1 - widest).min(255 - 4 - widest - 1 - 1 - widest - ".json.partial".len());
    let ran = fixture.run_episode(Run {
        episode: Some(format!("{}x", "e".repeat(room))),
        ..Run::default()
    });
    rejected(&fixture, &ran, "1 characters too long");
    assert!(
        !fixture.at("artifacts").exists(),
        "nothing was written under the artifacts"
    );
    let ran = fixture.run_episode(Run {
        episode: Some("e".repeat(room)),
        ..Run::default()
    });
    assert_eq!(
        verdict(&ran),
        held(),
        "a name at the bound runs the episode: {}",
        ran.out()
    );
    let tokens = fixture.logged("create-tokens.log");
    assert!(tokens[0].len() <= 64, "{tokens:?}");
    let mut wide = crate::fis_support::profiles();
    if let Value::Object(top) = &mut wide
        && let Some(Value::Object(declared)) = top.get_mut("profiles")
    {
        let moved = declared
            .remove("fis-write-latency")
            .expect("the profile stands");
        declared.insert("p".repeat(120), moved);
    }
    let path = written(&fixture, "wide-profiles.json", &wide);
    fixture.clear_calls();
    let ran = fixture.run_episode(Run {
        episode: Some("e".repeat(106)),
        manifest: Some(path.clone()),
        ..Run::default()
    });
    rejected(&fixture, &ran, "too long for the receipt file name");
    if let Value::Object(top) = &mut wide
        && let Some(Value::Object(declared)) = top.get_mut("profiles")
    {
        let moved = declared
            .remove(&"p".repeat(120))
            .expect("the profile stands");
        declared.insert("p".repeat(100), moved);
    }
    fs::write(&path, json::line(&wide)).expect("written");
    let ran = fixture.run_episode(Run {
        episode: Some("e".repeat(37)),
        manifest: Some(path.clone()),
        ..Run::default()
    });
    rejected(
        &fixture,
        &ran,
        "1 characters too long for the receipt file name",
    );
    let ran = fixture.run_episode(Run {
        episode: Some("e".repeat(36)),
        manifest: Some(path),
        ..Run::default()
    });
    assert_ne!(ran.code, Some(2), "{}", ran.out());
    assert!(
        fixture
            .calls()
            .iter()
            .any(|call| call == "ec2 describe-volumes")
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_manifest_profile_name_that_is_not_one_path_component_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("profile-name");
    let manifest = profiles_with(|manifest| {
        let copied = profile_mut(manifest, "fis-read-latency").clone();
        if let Value::Object(top) = manifest
            && let Some(Value::Object(declared)) = top.get_mut("profiles")
        {
            declared.insert("../escape", Value::Object(copied));
        }
    });
    let path = written(&fixture, "escape-profiles.json", &manifest);
    let ran = fixture.run_episode(Run {
        manifest: Some(path),
        ..Run::default()
    });
    rejected(&fixture, &ran, "manifest profile");
    assert!(ran.out().contains("episode name"), "{}", ran.out());
    assert!(
        !fixture.at("artifacts").exists(),
        "nothing was written under the artifacts"
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_manifest_profile_with_an_unknown_attachment_mode_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("attachment-mode");
    let manifest = profiles_with(|manifest| {
        profile_mut(manifest, "fis-read-latency").insert("attachment", string("shared"));
    });
    let path = written(&fixture, "attachment-profiles.json", &manifest);
    set_operator(
        &mut fixture,
        "attachments",
        object(vec![(
            VOLUME,
            Value::Array(vec![string("i-1"), string("i-2")]),
        )]),
    );
    let two = value(
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    );
    fixture.plan(Some(volumes(vec![volume(&[("Attachments", two)])])), None);
    let ran = fixture.run_episode(Run {
        manifest: Some(path),
        ..Run::default()
    });
    rejected(&fixture, &ran, "rejected input");
    assert!(ran.out().contains("attachment"), "{}", ran.out());
}

fn multi_attach() -> Value {
    volume(&[
        ("VolumeType", string("io2")),
        ("MultiAttachEnabled", Value::Bool(true)),
    ])
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_multi_attach_contract_declares_one_instance_and_a_campaign_serves_one_mode() {
    let mut fixture = Fixture::new("multi-attach");
    fixture.plan(Some(volumes(vec![multi_attach()])), None);
    let declared: [Vec<Value>; 2] = [Vec::new(), vec![string("i-1"), string("i-2")]];
    for instances in declared {
        set_operator(
            &mut fixture,
            "attachments",
            object(vec![(VOLUME, Value::Array(instances))]),
        );
        fixture.clear_calls();
        let ran = fixture.run_episode(Run {
            profile: Some("fis-read-latency-multi-attach"),
            ..Run::default()
        });
        rejected(&fixture, &ran, "takes exactly one instance");
    }
    set_operator(
        &mut fixture,
        "attachments",
        object(vec![(VOLUME, Value::Array(vec![string("i-1")]))]),
    );
    fixture.clear_calls();
    let ran = fixture.run_episode(Run {
        profile: Some("fis-read-latency fis-read-latency-multi-attach"),
        campaign: true,
        ..Run::default()
    });
    rejected(&fixture, &ran, "one volume serves one mode");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_latency_profile_whose_direction_flags_are_not_booleans_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("direction");
    let manifest = profiles_with(|manifest| {
        profile_mut(manifest, "fis-read-latency").insert("write", string("false"));
    });
    let path = written(&fixture, "direction-profiles.json", &manifest);
    let ran = fixture.run_episode(Run {
        manifest: Some(path),
        ..Run::default()
    });
    rejected(&fixture, &ran, "rejected input");
    assert!(ran.out().contains("write"), "{}", ran.out());
    assert!(
        !fixture.at("template.json").exists(),
        "no template carried the misread direction"
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_profile_whose_latency_or_action_the_manifest_cannot_shape_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("latency-shape");
    let cases: [(&str, &str, &str, Option<Value>, &str); 5] = [
        (
            "missing latency",
            "fis-read-latency",
            "latency_ms",
            None,
            "latency_ms",
        ),
        (
            "string latency",
            "fis-read-latency",
            "latency_ms",
            Some(string("10")),
            "latency_ms",
        ),
        (
            "boolean latency",
            "fis-read-latency",
            "latency_ms",
            Some(Value::Bool(true)),
            "latency_ms",
        ),
        (
            "no direction",
            "fis-read-latency",
            "read",
            Some(Value::Bool(false)),
            "direction",
        ),
        (
            "unlisted action",
            "fis-pause",
            "action",
            Some(string("aws:ebs:detach-volume")),
            "eligible_types",
        ),
    ];
    for (name, profile, key, changed, reason) in cases {
        let manifest = profiles_with(|manifest| {
            let members = profile_mut(manifest, profile);
            match changed {
                Some(changed) => members.insert(key, changed),
                None => {
                    members.remove(key).expect("the member stands");
                }
            }
        });
        let path = written(
            &fixture,
            &format!("{}-profiles.json", name.replace(' ', "-")),
            &manifest,
        );
        fixture.clear_calls();
        let ran = fixture.run_episode(Run {
            profile: Some(profile),
            manifest: Some(path),
            ..Run::default()
        });
        rejected(&fixture, &ran, "rejected input");
        assert!(ran.out().contains(reason), "{name}: {}", ran.out());
        assert!(
            !fixture.at("lane-ran").exists(),
            "{name}: the case never started"
        );
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_zero_polling_interval_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("poll-zero");
    let ran = fixture.run_episode(Run {
        extra: vec![OsString::from("--poll"), OsString::from("0")],
        ..Run::default()
    });
    assert_eq!(ran.code, Some(2), "{}", ran.out());
    assert!(ran.out().contains("--poll"), "{}", ran.out());
    assert!(
        ran.stderr
            .contains("error: argument --poll: '0' is not a duration above zero")
    );
    assert_eq!(ran.stdout, "");
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "nothing was described or injected"
    );
    assert!(
        !fixture.at("artifacts").exists(),
        "nothing was written under the artifacts"
    );
}

fn whole(document: &Value, path: &[&str]) -> u64 {
    match crate::fis_support::member(document, path) {
        Value::Integer(whole) => whole.to_string().parse().expect("whole seconds"),
        other => panic!("whole seconds at {path:?}, not {other:?}"),
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_campaign_budget_counts_every_bounded_phase() {
    let mut fixture = Fixture::new("budget-phases");
    set_operator(
        &mut fixture,
        "effect_timeout_seconds",
        Value::Integer(130u64.into()),
    );
    fixture.write_operator();
    let (custody, operator, aws) = (
        fixture.at("custody"),
        fixture.at("operator.json"),
        fixture.aws_word(),
    );
    let ran = fixture.run_own(&[
        "campaign",
        "--custody",
        custody.to_str().expect("UTF-8"),
        "--operator",
        operator.to_str().expect("UTF-8"),
        "--profiles",
        "fis-read-latency fis-pause",
        "--budget-seconds",
        "6000",
        "--aws",
        &aws,
    ]);
    assert_eq!(ran.code, Some(2), "{}", ran.out());
    let profiles = crate::fis_support::profiles();
    let lane = value(
        &fs::read_to_string(crate::fis_support::hardware_manifest()).expect("the manifest reads"),
    );
    let mut needed = 0;
    for name in ["fis-read-latency", "fis-pause"] {
        let profile = crate::fis_support::member(&profiles, &["profiles", name]);
        let (lane_profile, role) = match (
            crate::fis_support::member(profile, &["lane", "profile"]),
            crate::fis_support::member(profile, &["lane", "role"]),
        ) {
            (Value::String(profile), Value::String(role)) => {
                (profile.to_string(), role.to_string())
            }
            other => panic!("a lane, not {other:?}"),
        };
        let cases = crate::fis_support::member(
            &lane,
            &["profiles", &lane_profile, "roles", &role, "cases"],
        );
        let Value::Array(cases) = cases else {
            panic!("a role's cases");
        };
        let grace = cases
            .iter()
            .map(|case| whole(case, &["grace"]))
            .max()
            .expect("a case");
        let close = grace + 10 + 30;
        needed += 60
            + (whole(profile, &["ready_seconds"])
                + whole(profile, &["duration_seconds"])
                + 5 * 130
                + 3 * 60
                + 2 * 60
                + 2 * (130 + 60)
                + 7 * 5)
            + whole(profile, &["case_seconds"])
            + close;
    }
    let expected = format!("need up to {needed} s, past the 6000 s budget");
    assert!(ran.stdout.contains(&expected), "{expected}: {}", ran.out());
    assert!(!fixture.at("calls.log").exists());
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_operator_contract_without_a_positive_effect_timeout_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("effect-positive");
    for changed in [Value::Integer(0u64.into()), value("-3"), string("60")] {
        set_operator(&mut fixture, "effect_timeout_seconds", changed);
        fixture.clear_calls();
        let ran = fixture.run_episode(Run::default());
        rejected(&fixture, &ran, "effect_timeout_seconds");
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_operator_contract_with_a_malformed_field_is_rejected_before_any_call() {
    let mut fixture = Fixture::new("malformed-field");
    let base = fixture.operator.clone();
    let rows = [
        ("attachments", "null"),
        ("attachments", r#"["vol-0123456789abcdef0"]"#),
        ("attachments", r#"{"vol-0123456789abcdef0": "i-1"}"#),
        ("volumes", r#""vol-0123456789abcdef0""#),
        ("volumes", "[1]"),
        ("stop_alarms", r#""alarm""#),
        ("region", "7"),
        ("account", "null"),
        ("role_arn", "[]"),
    ];
    for (field, changed) in rows {
        fixture.operator = base.clone();
        set_operator(&mut fixture, field, value(changed));
        fixture.clear_calls();
        let ran = fixture.run_episode(Run::default());
        rejected(&fixture, &ran, "rejected input");
        assert!(ran.out().contains(field), "{field}: {}", ran.out());
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_operator_document_that_is_not_an_object_is_rejected_before_any_call() {
    let fixture = Fixture::new("operator-document");
    for text in ["null", "[]", r#""contract""#, "7"] {
        fs::write(fixture.at("operator.json"), text).expect("the contract is written");
        fixture.clear_calls();
        let (custody, operator, aws) = (
            fixture.at("custody"),
            fixture.at("operator.json"),
            fixture.aws_word(),
        );
        let ran = fixture.run_own(&[
            "episode",
            "--custody",
            custody.to_str().expect("UTF-8"),
            "--profile",
            "fis-read-latency",
            "--operator",
            operator.to_str().expect("UTF-8"),
            "--aws",
            &aws,
        ]);
        assert_eq!(ran.code, Some(2), "{text}: {}", ran.out());
        assert!(
            ran.stdout.contains("rejected input"),
            "{text}: {}",
            ran.out()
        );
        assert!(!ran.stderr.contains("Traceback"), "{text}");
        assert_eq!(fixture.calls(), Vec::<String>::new());
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_campaign_past_its_budget_or_naming_an_undeclared_profile_is_rejected() {
    let fixture = Fixture::new("campaign-budget");
    fixture.write_operator();
    let twins = "fis-read-latency-multi-attach fis-family-stop-multi-attach";
    let rows = [
        ("fis-read-latency fis-pause", "100", "past the 100 s budget"),
        (twins, "100", "past the 100 s budget"),
        (
            "fis-read-latency fis-paus",
            "11000",
            "undeclared profiles ['fis-paus']",
        ),
    ];
    for (profiles, budget, reason) in rows {
        let paths: Vec<String> = ["custody", "operator.json", "artifacts", "observer"]
            .iter()
            .map(|name| fixture.at(name).to_str().expect("UTF-8").to_owned())
            .collect();
        let (lane, aws) = (fixture.lane_word(), fixture.aws_word());
        let ran = fixture.run_own(&[
            "campaign",
            "--custody",
            &paths[0],
            "--operator",
            &paths[1],
            "--artifacts",
            &paths[2],
            "--observer",
            &paths[3],
            "--lane",
            &lane,
            "--profiles",
            profiles,
            "--budget-seconds",
            budget,
            "--aws",
            &aws,
        ]);
        assert_eq!(ran.code, Some(2), "{profiles}: {}", ran.out());
        assert!(ran.stdout.contains(reason), "{reason}: {}", ran.out());
        assert!(
            !fixture.at("calls.log").exists(),
            "nothing was described or injected"
        );
    }
}

fn without_aws(fixture: &mut Fixture, path: &std::path::Path) -> Ran {
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(1u64.into()))]);
    fixture.write_operator();
    let mut argv = fixture.argv(&Run::default(), &manifest);
    let at = argv
        .iter()
        .position(|word| word == "--aws")
        .expect("the words name --aws");
    argv.drain(at..at + 2);
    let entry = std::env::join_paths([path])
        .unwrap_or_else(|error| panic!("{} is no PATH entry: {error}", path.display()));
    let environ = fixture.environ(&[("PATH", Some(entry))]);
    fixture.finish(
        fixture
            .start(&argv, &environ)
            .wait(crate::fis_support::process::LIMIT),
    )
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_entry_with_no_aws_named_and_none_on_its_path_makes_no_call() {
    let mut fixture = Fixture::new("no-aws");
    fixture.plan(Some(volumes(Vec::new())), None);
    let empty = fixture.at("empty");
    fs::create_dir(&empty).expect("the directory is made");
    let ran = without_aws(&mut fixture, &empty);
    assert_eq!(
        verdict(&ran),
        (Some(1), "INCONCLUSIVE".to_owned()),
        "{}",
        ran.out()
    );
    assert_eq!(
        ran.text("first_failure"),
        "the volumes could not be described"
    );
    assert_eq!(fixture.calls(), Vec::<String>::new(), "no call was made");
    assert!(!fixture.at("lane-ran").exists(), "no case was started");
    let found = fixture.at("found");
    fs::create_dir(&found).expect("the directory is made");
    crate::fis_support::role::plant(&found.join("aws"), "aws", &fixture.starts);
    let ran = without_aws(&mut fixture, &found);
    assert_eq!(
        verdict(&ran),
        (Some(2), "INVALID".to_owned()),
        "{}",
        ran.out()
    );
    assert_eq!(
        fixture.calls(),
        ["ec2 describe-volumes"],
        "the stand-in on PATH was called"
    );
    assert!(!fixture.at("lane-ran").exists(), "no case was started");
}

fn describe_that_signals(
    signal: libc::c_int,
    volumes: Vec<Value>,
    other: Option<u32>,
) -> (std::process::ExitStatus, String, String, Fixture) {
    let mut fixture = Fixture::new("signalled");
    fixture.plan(
        Some(object(vec![
            ("volumes", Value::Array(volumes)),
            (
                "signal_parent",
                object(vec![(
                    "describe-volumes",
                    Value::Integer(u64::try_from(signal).expect("a signal number").into()),
                )]),
            ),
        ])),
        None,
    );
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(1u64.into()))]);
    fixture.write_operator();
    let argv = fixture.argv(&Run::default(), &manifest);
    let environ = fixture.environ(&[]);
    let target = fixture.at("signal-target");
    let mut program = vec![
        OsString::from("/usr/bin/env"),
        OsString::from("--default-signal=HUP"),
        fixture.controller.clone().into_os_string(),
    ];
    match other {
        Some(other) => fs::write(&target, other.to_string()).expect("the target is written"),
        None => {
            let names_itself = [
                OsString::from("/bin/sh"),
                OsString::from("-c"),
                OsString::from("printf %s \"$$\" > \"$0\" && exec \"$@\""),
                target.clone().into_os_string(),
            ];
            program.splice(0..0, names_itself);
        }
    }
    fixture.program = Some(program);
    let running = fixture.start(&argv, &environ);
    fixture.program = None;
    let controller = running.pid();
    let (status, out, err) = running.wait(crate::fis_support::process::LIMIT);
    let named = fs::read_to_string(&target).expect("the target reads");
    assert_eq!(
        named == controller.to_string(),
        other.is_none(),
        "the stand-in's target is the controller the fixture held unreaped, or the other process"
    );
    (status, out, err, fixture)
}

fn signalled_at_the_describe(
    signal: libc::c_int,
) -> (std::process::ExitStatus, String, String, Fixture) {
    let ran = describe_that_signals(signal, vec![volume(&[])], None);
    assert_eq!(
        fs::read_to_string(ran.3.at("signal-sent")).expect("the stand-in reports"),
        "sent",
        "the stand-in signalled its parent from inside the describe"
    );
    assert_eq!(
        ran.3.calls(),
        ["ec2 describe-volumes"],
        "{}{}",
        ran.1,
        ran.2
    );
    ran
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_hangup_reaches_no_signal_record_and_ends_the_controller_by_its_default_action() {
    use std::os::unix::process::ExitStatusExt;
    let (status, out, err, fixture) = signalled_at_the_describe(libc::SIGHUP);
    assert_eq!(status.signal(), Some(libc::SIGHUP), "{out}{err}");
    assert!(
        !fixture
            .at("artifacts/fis-fis-read-latency-e1.json")
            .exists(),
        "no receipt"
    );
    let (status, out, err, fixture) = signalled_at_the_describe(libc::SIGTERM);
    assert_eq!(status.code(), Some(5), "{out}{err}");
    let ran = fixture.finish((status, out, err));
    assert_eq!(ran.text("status"), "CONTROLLER_LOST");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_stand_in_whose_parent_is_another_process_sends_no_signal() {
    let mut other = std::process::Command::new("/usr/bin/sleep")
        .arg("120")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the other process starts");
    let (status, out, err, fixture) =
        describe_that_signals(libc::SIGTERM, Vec::new(), Some(other.id()));
    let sent = fs::read_to_string(fixture.at("signal-sent")).expect("the stand-in reports");
    let runs = matches!(other.try_wait(), Ok(None));
    if runs {
        other.kill().expect("the other process is killed");
        other.wait().expect("the other process is reaped");
    }
    assert_eq!(sent, "withheld");
    assert!(runs, "the process the case named got no signal");
    assert_eq!(
        status.code(),
        Some(2),
        "the controller got no signal: {out}{err}"
    );
    let ran = fixture.finish((status, out, err));
    assert_eq!(ran.text("verdict"), "INVALID");
}
