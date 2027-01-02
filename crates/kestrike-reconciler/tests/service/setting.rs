//! The setting `lab_acts` at the built program of a build without the lab cfg: each word that loads the
//! configuration refuses the file by the member's name and ends at status 2.

use super::*;

/// ACT-SETTING: `init`, `run`, `verdict` and `check` each end at status 2 with the one line that names the
/// member, and `init` makes no state directory. A lab build takes the member, so the case holds nothing of
/// it. A program that took the member and planned, and one that started to act, each fail here.
#[test]
fn a_program_without_the_lab_cfg_refuses_lab_acts_at_each_word_and_makes_no_state_directory() {
    if kestrike_reconciler::act::LAB {
        return;
    }
    let scratch = Scratch::new("lab-acts-refused");
    let config = scratch.config(|config| {
        config["lab_acts"] = json!({ "assignment": "/etc/kestrike/assignment", "host_key": "/etc/kestrike/host.key" });
    });
    let line = format!(
        "kestrike-reconciler: {}: configuration field \"lab_acts\": this build carries out no plan and reads the \
         member in no word; a lab build alone takes it, and a service without it plans only\n",
        config.display()
    );
    let candidate = scratch.path().join("directory.json");
    for name in ["init", "run", "verdict", "check"] {
        let mut args = vec![name.as_ref(), "--config".as_ref(), config.as_os_str()];
        if name == "check" {
            args.extend(["--candidate".as_ref(), candidate.as_os_str()]);
        }
        let output = binary(&args);
        let violation = "a program without the lab cfg takes the member lab_acts";
        assert_eq!(output.status.code(), Some(2), "{violation}: {name}");
        assert_eq!(raw_stderr(&output), line, "{name}");
        assert!(output.stdout.is_empty(), "{name}");
    }
    assert!(!scratch.path().join("state").exists());
}
