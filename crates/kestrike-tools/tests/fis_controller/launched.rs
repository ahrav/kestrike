use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use kestrike_tools::hardware_host::{BOOT_ID, boot_id, held_custody};
use kestrike_tools::json::{self, Value};

use crate::fis_support::owner::one_owner_case;
use crate::fis_support::process::{Fixture, PLATFORM, Ran, Run, volume};
use crate::fis_support::role_aws::{get, object, string};
use crate::fis_support::takeover::takeover_free;
use crate::fis_support::{VOLUME, member, member_mut};
use crate::restart::shell_word as word;

use super::case_support::{
    held, observe, observe_with, plan_on_the_volume as plan, read_json as read, script, text,
    verdict,
};

fn answered_by_the_stand_in(fixture: &Fixture, ran: &Ran) {
    assert_eq!(
        fixture.logged("python3.log").first().map(String::as_str),
        Some("stand-in"),
        "{}",
        ran.out()
    );
}

fn on_multi_attach(fixture: &Fixture) {
    let multi_attach = volume(&[
        ("VolumeType", string("io2")),
        ("MultiAttachEnabled", Value::Bool(true)),
    ]);
    fixture.plan(
        Some(object(vec![("volumes", Value::Array(vec![multi_attach]))])),
        Some(observe(&["timeout", "restored"])),
    );
}

fn refused_at_its_end(fixture: Fixture) -> String {
    let ended = catch_unwind(AssertUnwindSafe(move || drop(fixture)));
    let payload = ended.expect_err("the fixture's end refuses the requests");
    match (
        payload.downcast_ref::<String>(),
        payload.downcast_ref::<&str>(),
    ) {
        (Some(message), _) => message.clone(),
        (None, Some(message)) => (*message).to_owned(),
        (None, None) => panic!("the fixture's end panics with a message"),
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_lane_supervisor_that_dies_by_a_signal_leaves_custody_unknown_and_exits_held() {
    let mut fixture = Fixture::new("lane-killed");
    let lane = object(vec![("die_after_ready", Value::Bool(true))]);
    plan(&fixture, Vec::new(), lane);
    let ran = fixture.run_episode(Run {
        profile: Some("fis-read-latency fis-pause"),
        campaign: true,
        ..Run::default()
    });
    assert_eq!(ran.code, Some(4), "{}", ran.out());
    assert!(
        ran.text("custody_unknown").contains("died by signal 9"),
        "{}",
        ran.out()
    );
    assert_eq!(
        ran.get("case_exit"),
        Some(&crate::fis_support::value("-9")),
        "{}",
        ran.out()
    );
    assert!(ran.out().contains("fis-pause: unrun"), "{}", ran.out());
    let marker = read(&fixture.at("custody/fis-e1-fis-read-latency.json"));
    assert!(
        text(&marker, "custody").contains("custody is unknown"),
        "{marker:?}"
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_unconfirmed_fault_end_quarantines_the_host_for_the_next_campaign() {
    let mut fixture = Fixture::new("unconfirmed-end");
    let aws = vec![
        ("run_seconds", Value::Integer(100u64.into())),
        ("volume_status", string("impaired")),
    ];
    plan(&fixture, aws, observe(&["restored"]));
    let ran = fixture.run_episode(Run::default());
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    let custody = fixture.at("custody");
    let quarantine = custody.join("fis-e1.json");
    assert_eq!(
        Path::new(&ran.text("quarantine")),
        quarantine.as_path(),
        "{}",
        ran.out()
    );
    assert!(quarantine.exists(), "{}", quarantine.display());
    let record = read(&quarantine);
    assert_eq!(get(&record, "pgid"), Some(&Value::Null), "{record:?}");
    let recorded = text(&record, "custody");
    let start = format!("start token {}", ran.text("start_token"));
    for named in ["unconfirmed", "experiment EXP1", "template EXT1", &start] {
        assert!(recorded.contains(named), "{named}: {recorded}");
    }
    assert_eq!(
        (ran.text("experiment_id"), ran.text("template_id")),
        ("EXP1".to_owned(), "EXT1".to_owned())
    );
    assert_eq!(
        get(&record, "durable"),
        Some(&Value::Bool(true)),
        "{record:?}"
    );
    let current = boot_id(Path::new(BOOT_ID)).expect("this host's boot identity reads");
    let mut earlier = current.to_string();
    let first = if earlier.starts_with('0') { "1" } else { "0" };
    earlier.replace_range(0..1, first);
    let mut rebooted = record.clone();
    *member_mut(&mut rebooted, &["boot"]) = string(&earlier);
    fs::write(&quarantine, json::line(&rebooted)).expect("the marker is rewritten");
    let mut passed = rebooted.clone();
    *member_mut(&mut passed, &["durable"]) = Value::Bool(false);
    let other = fixture.at("custody-of-another-boot");
    fs::create_dir(&other).expect("the control's directory is made");
    let passing = other.join("fis-e1.json");
    fs::write(&passing, json::line(&passed)).expect("the control's marker is written");
    let freed = held_custody(&other, Path::new("/proc"), Path::new(BOOT_ID))
        .expect("the control's directory reads");
    assert!(
        freed.is_empty() && !passing.exists(),
        "a marker of another boot that is not durable is removed: {freed:?}"
    );
    let held = held_custody(&custody, Path::new("/proc"), Path::new(BOOT_ID))
        .expect("the custody directory reads");
    assert_eq!(held.len(), 1, "held across a reboot: {held:?}");
    assert!(
        held[0]
            .to_string()
            .contains("once the hazard is confirmed over"),
        "{held:?}"
    );
    assert!(quarantine.exists());
    plan(&fixture, Vec::new(), observe(&["timeout", "restored"]));
    let campaign = || Run {
        campaign: true,
        keep_custody: true,
        ..Run::default()
    };
    fixture.clear_calls();
    let ran = fixture.run_episode(campaign());
    assert_eq!(ran.code, Some(4), "{}", ran.out());
    assert!(
        ran.out().contains("custody held on this host"),
        "{}",
        ran.out()
    );
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "nothing ran beside the unconfirmed fault"
    );
    fs::remove_file(&quarantine).expect("the operator removes the marker");
    let ran = fixture.run_episode(campaign());
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    assert_eq!(
        fixture.count("fis start-experiment"),
        1,
        "{:?}",
        fixture.calls()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_lane_inherits_the_host_reservation() {
    let mut fixture = Fixture::new("reservation");
    let ran = fixture.run_episode(Run::default());
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    answered_by_the_stand_in(&fixture, &ran);
    assert_eq!(
        fs::read_to_string(fixture.at("lane-holds-reservation")).expect("the lane looked"),
        "True",
        "the lane holds the host's reservation"
    );
    let lock = fixture.at("custody/fis.lock").display().to_string();
    assert_eq!(
        fs::read_to_string(fixture.at("lane-locks.log")).expect("the lane listed its locks"),
        format!("{lock}\texclusive"),
        "the reservation the lane holds is the case's own, under its exclusive lock"
    );
    let bytes = fs::read(&fixture.hardware_manifest).expect("the hardware manifest reads");
    let admitted = get(
        ran.get("hardware_manifest").expect("the credit names it"),
        "sha256",
    );
    assert_eq!(
        admitted,
        Some(&string(&kestrike_tools::python::hexdigest(&bytes))),
        "{}",
        ran.out()
    );
    let receipt = read(Path::new(&ran.text("lane_receipt")));
    let platform = member(&receipt, &["hardware", "platform"]);
    let hardware = read(&fixture.hardware_manifest);
    let Value::Object(row) = member(&hardware, &["platforms", PLATFORM]) else {
        panic!("the case's manifest holds the row {PLATFORM}");
    };
    assert_eq!(
        get(platform, "row"),
        Some(&string(PLATFORM)),
        "{platform:?}"
    );
    for (key, admitted) in row.iter() {
        assert_eq!(
            get(platform, &key.to_string()),
            Some(admitted),
            "{key} of the case's row"
        );
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_chatty_case_never_blocks_on_its_output() {
    let mut fixture = Fixture::new("chatty");
    let chatter = ("chatter_bytes", Value::Integer((1u64 << 20).into()));
    let lane = observe_with(&["timeout", "restored"], vec![chatter]);
    plan(&fixture, Vec::new(), lane);
    let ran = fixture.run_episode(Run::default());
    assert_eq!(verdict(&ran), held(), "{}", ran.out());
    assert!(
        !ran.text("lane_receipt").is_empty(),
        "the receipt line was read from the case's log"
    );
    let log = fs::metadata(fixture.at("artifacts/fis-e1.case.log")).expect("the case's log");
    assert!(log.len() > 1 << 20, "{} bytes", log.len());
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_one_owner_case_check_fails_on_a_case_launched_in_another_role() {
    let mut fixture = Fixture::new("second-role");
    let mut hardware = read(&fixture.hardware_manifest);
    let roles = member_mut(&mut hardware, &["profiles", "fis-read", "roles"]);
    let owner = get(roles, "owner").expect("the owner role").clone();
    if let Value::Object(roles) = roles {
        roles.insert("second", owner);
    }
    fs::write(&fixture.hardware_manifest, json::line(&hardware)).expect("written");
    let path = fixture.manifest(&[("duration_seconds", Value::Integer(1u64.into()))]);
    let mut loaded = fixture.loaded.clone();
    let profile = ["profiles", "fis-read-latency-multi-attach", "lane", "role"];
    *member_mut(&mut loaded, &profile) = string("second");
    fs::write(&path, json::line(&loaded)).expect("written");
    on_multi_attach(&fixture);
    let ran = fixture.run_episode(Run {
        profile: Some("fis-read-latency-multi-attach"),
        manifest: Some(path),
        ..Run::default()
    });
    assert!(fixture.count("fis start-experiment") >= 1, "{}", ran.out());
    answered_by_the_stand_in(&fixture, &ran);
    let launches = fixture.logged("launches.log");
    assert_eq!(launches, ["fis-read/second"]);
    assert!(
        !one_owner_case(launches.iter().map(String::as_str), "fis-read"),
        "the planted role fails the check"
    );
}

fn wrapped(fixture: &mut Fixture, wrapper: &Path) -> Ran {
    on_multi_attach(fixture);
    fixture.run_episode(Run {
        profile: Some("fis-read-latency-multi-attach"),
        extra: vec!["--aws".into(), word(wrapper).into()],
        ..Run::default()
    })
}

#[derive(Clone, Copy)]
enum Planted {
    First,
    BeforeTheStart,
    Last,
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_no_takeover_check_fails_on_a_planted_attach_request() {
    let wrappers = [
        (Planted::First, "first"),
        (Planted::BeforeTheStart, "before the start"),
        (Planted::Last, "last"),
    ];
    for (planted_at, name) in wrappers {
        let mut fixture = Fixture::new("planted-attach");
        let (fake, planted) = (fixture.aws_word(), word(&fixture.at("planted")));
        let attach = format!(
            "if [ ! -e {planted} ]; then : > {planted}; {fake} ec2 attach-volume >/dev/null 2>&1; fi"
        );
        let body = match planted_at {
            Planted::First => format!("{attach}\nexec {fake} \"$@\"\n"),
            Planted::BeforeTheStart => {
                format!("if [ \"$2\" = start-experiment ]; then {attach}; fi\nexec {fake} \"$@\"\n")
            }
            Planted::Last => format!(
                "{fake} \"$@\"\ncode=$?\nif [ \"$2\" = list-experiments ]; then {attach}; fi\nexit $code\n"
            ),
        };
        let wrapper = script(&fixture.at("aws-takeover"), &format!("#!/bin/sh\n{body}"));
        let ran = wrapped(&mut fixture, &wrapper);
        assert_eq!(verdict(&ran), held(), "{name}: {}", ran.out());
        let calls = fixture.calls();
        let attach = "ec2 attach-volume";
        assert_eq!(fixture.count(attach), 1, "{name}: {calls:?}");
        let at = calls
            .iter()
            .position(|call| call == attach)
            .expect("logged");
        match planted_at {
            Planted::First => assert_eq!(at, 0, "{calls:?}"),
            Planted::Last => assert_eq!(at, calls.len() - 1, "{calls:?}"),
            Planted::BeforeTheStart => {
                assert_eq!(calls[at + 1], "fis start-experiment", "{calls:?}");
            }
        }
        assert!(
            !takeover_free(calls.iter().map(String::as_str)),
            "{name}: the planted attach request fails the check"
        );
        assert_eq!(fixture.undocumented(), [attach], "{name}");
        let refused = refused_at_its_end(fixture);
        assert!(
            refused.contains("outside its documented ones"),
            "{name}: {refused}"
        );
    }
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn the_request_check_fails_on_a_filtered_describe_and_an_unfiltered_listing() {
    let filtered = format!(
        "ec2 describe-volumes --volume-ids {VOLUME} --region us-east-1 --output json --query Volumes[0]"
    );
    let mutations = [
        (
            "a filtered describe",
            "if [ \"$2\" = describe-volumes ]; then exec {fake} \"$@\" --query 'Volumes[0]'; fi\n",
            filtered.as_str(),
        ),
        (
            "an unfiltered listing",
            "if [ \"$2\" = list-experiments ]; then service=$1; verb=$2; shift 4; \
             exec {fake} \"$service\" \"$verb\" \"$@\"; fi\n",
            "fis list-experiments --region us-east-1 --output json",
        ),
    ];
    for (name, change, altered) in mutations {
        let mut fixture = Fixture::new("altered-request");
        let fake = fixture.aws_word();
        let body = format!(
            "#!/bin/sh\n{}exec {fake} \"$@\"\n",
            change.replace("{fake}", &fake)
        );
        let wrapper = script(&fixture.at("aws-altered"), &body);
        let ran = wrapped(&mut fixture, &wrapper);
        assert_eq!(verdict(&ran), held(), "{name}: {}", ran.out());
        let off = fixture.undocumented();
        assert!(
            !off.is_empty() && off.iter().all(|request| request == altered),
            "{name}: {off:?}"
        );
        let verb: Vec<&str> = altered.split(' ').take(2).collect();
        assert_eq!(off.len(), fixture.count(&verb.join(" ")), "{name}");
        let refused = refused_at_its_end(fixture);
        assert!(
            refused.contains("outside its documented ones"),
            "{name}: {refused}"
        );
    }
}
