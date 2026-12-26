//! The cases read the files of each lane kind against a planted inventory.

use super::lane_evidence;
use crate::json::{self, Text};

const INVENTORY: &str = r#"{
    "qualified": {"isa-x86-64": {"target": "isa"}, "fuzz": {}, "workspace": {}, "miri": {"target": "m"}},
    "miri": {"controls": [{}, {}, {}]}
}"#;

fn files(job: &str, profile_files: &[&str]) -> String {
    let inventory = json::parse(INVENTORY).unwrap();
    let profile_files: Vec<Text> = profile_files.iter().map(|name| Text::from(*name)).collect();
    let files = lane_evidence(&inventory, &Text::from(job), &profile_files).unwrap();
    Text::join(" ", &files).to_str().unwrap().to_owned()
}

#[test]
fn a_lane_binds_its_judges_raw_files_and_a_job_with_none_binds_nothing() {
    let selected = "list.txt ignored.txt run.txt exit.txt";
    assert_eq!(
        files("isa-x86-64", &[]),
        format!("report.json pins.txt {selected}")
    );
    assert_eq!(
        files("loom", &[]),
        format!("report.json pins.txt loom-env.txt {selected}")
    );
    assert_eq!(files("rc11", &[]), "report.json identity.json pins.txt");
    assert_eq!(
        files("tag-compare-aarch64", &[]),
        "report.json identity.json pins.txt extents.json callers.txt exit.txt"
    );
    assert_eq!(files("campaigns", &["run.json"]), "");
    assert_eq!(files("barriers", &[]), "");
    // The inventory's fuzz lane named `workspace` binds the fuzz files, and a job with an
    // entry of its own keeps it whatever the inventory declares under its name.
    assert!(files("fuzz", &[]).starts_with("fuzz.json pins.txt exit.txt run.txt campaign.txt"));
    assert_eq!(files("workspace", &[]), files("fuzz", &[]));
    assert_eq!(
        files("miri", &["run.json"]),
        format!(
            "report.json pins.txt controls.txt {selected} control-1.txt control-2.txt control-3.txt"
        )
    );
    assert_eq!(
        files("kani", &["run.json", "batch-1.cmd"]),
        "report.json identity.json pins.txt kani-list.json kani-list.d Cargo.lock run.json \
         batch-1.cmd"
    );
}
