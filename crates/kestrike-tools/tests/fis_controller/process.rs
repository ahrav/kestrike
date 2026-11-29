use std::ffi::OsString;
use std::fs;

use kestrike_tools::json::Value;

use crate::fis_support::process::{Fixture, Run, volume};
use crate::fis_support::role_aws::{object, string};

fn plan_volumes() -> Value {
    object(vec![("volumes", Value::Array(vec![volume(&[])]))])
}

fn observe(names: &[&str]) -> Value {
    object(vec![(
        "observe",
        Value::Array(names.iter().map(|name| string(name)).collect()),
    )])
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn the_platform_row_is_admitted_from_the_hardware_manifest_the_case_runs_under() {
    let mut fixture = Fixture::new("platform-row");
    let mut hardware = crate::fis_support::value(
        &fs::read_to_string(&fixture.hardware_manifest).expect("the manifest reads"),
    );
    let rename = |object: &mut Value| {
        if let Value::Object(members) = object {
            let row = members.remove("x86_64-nitro-ebs").expect("the row stands");
            members.insert("override-row", row);
        }
    };
    if let Value::Object(top) = &mut hardware {
        rename(top.get_mut("platforms").expect("platforms"));
        if let Some(Value::Object(profiles)) = top.get_mut("profiles") {
            let names: Vec<String> = profiles.iter().map(|(name, _)| name.to_string()).collect();
            for name in names {
                let profile = profiles.get_mut(&name).expect("a profile");
                if let Value::Object(members) = profile {
                    rename(members.get_mut("platforms").expect("a profile's platforms"));
                }
            }
        }
    }
    fs::write(
        &fixture.hardware_manifest,
        kestrike_tools::json::line(&hardware),
    )
    .expect("the manifest is written");
    let ran = fixture.run_episode(Run::default());
    assert_eq!(ran.code, Some(2), "{}", ran.out());
    assert!(
        ran.out().contains(
            "no platform row 'x86_64-nitro-ebs'; name the host's row with KESTRIKE_HARDWARE_PLATFORM"
        ),
        "{}",
        ran.out()
    );
    assert_eq!(
        fixture.calls(),
        Vec::<String>::new(),
        "the refusal precedes every AWS call"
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
    assert_eq!(
        (ran.code, ran.get("verdict").cloned()),
        (Some(0), Some(string("HELD"))),
        "{}",
        ran.out()
    );
    let _ = plan_volumes();
    let _ = observe(&[]);
}
