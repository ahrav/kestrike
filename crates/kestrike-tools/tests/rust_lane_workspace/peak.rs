use std::path::Path;
use std::time::Duration;

use crate::pre_push_checks::push::top;
use crate::restart::{executable, shell_word};
use crate::rust_lane::suite::{PLANTED_ROW, body, first, made};
use crate::rust_lane::{Lane, tool};
use crate::rust_lane_deadline::{cut, lane_script};

const LIBRARY: &str = "#!/usr/bin/env bash\nprintf -v held '%*s' 67108864 ''\n";
const OWN: &str = "[ \"$PPID\" != \"${PEAK_RSS_RUNNER-}\" ] || awk '/^VmHWM:/{print $2}' \"/proc/$$/status\" > \"$PEAK_RSS_OWN\"\n";

#[test]
fn the_peak_runner_records_a_binary_that_a_stop_of_cargo_s_group_ends() {
    let Some(host) = tool::host() else { return };
    let lane = Lane::new();
    let record = lane.path("peak-rss.txt");
    let binary = lane.path("kestrike-0123abcd");
    let ready = lane.path("ready");
    executable(
        &binary,
        &format!(
            "{LIBRARY}until read -r group < <(ps -o pgid= -p \"$PPID\") && [ \"$group\" = \"$PPID\" ]; do sleep 0.05; done\n: > {}\nsleep 600 &\nwait\n",
            shell_word(&ready)
        ),
    );
    let leader = lane.path("leader");
    executable(
        &leader,
        &format!(
            "#!/usr/bin/env bash\n{} . peak-rss run {} &\nwait\n",
            shell_word(&tool::peak_binary(&host)),
            shell_word(&binary)
        ),
    );
    let mut bash = lane.command("bash");
    let program = format!(
        "{} . lane-supervise 600 {} &\ntool=$!\nuntil [ -e {} ]; do sleep 0.05; done\n\
         kill -TERM \"$tool\"\nwait \"$tool\" || true\n",
        shell_word(&tool::peak_binary(&host)),
        shell_word(&leader),
        shell_word(&ready)
    );
    bash.args(["-c", &program])
        .env("PEAK_RSS_RECORD", &record)
        .env_remove("PEAK_RSS_HOLD");
    let ran = lane.run_within(bash, Duration::from_secs(120));
    assert_eq!(ran.code, Some(0), "{ran:?}");
    lane.assert_no_remaining_processes(
        Duration::from_secs(120),
        "the stopped group and peak runner",
    );
    assert!(
        record.is_file(),
        "the runner wrote no line for the binary the stop ended"
    );
    let rows = lane.read("peak-rss.txt");
    let row = rows.lines().next().expect("the runner wrote one row");
    let [name, end, peak]: [&str; 3] = row
        .split('\t')
        .collect::<Vec<_>>()
        .try_into()
        .expect("three peak fields");
    assert_eq!((name, end), ("kestrike-0123abcd", "signal 15"));
    let peak: u64 = peak.parse().expect("peak size in KiB");
    assert!(
        peak >= 64 << 10,
        "the peak holds the 64 MiB the binary wrote: {row}"
    );
    assert_eq!(rows, format!("{name}\t{end}\t{peak}\n"));
}

#[test]
fn a_later_test_process_is_not_handed_the_peak_record_it_would_rewrite() {
    let Some(host) = tool::host() else { return };
    let lane = Lane::new();
    tool::stand_in_peak(lane.dir(), &host, None);
    executable(
        &lane.bin().join("rustc"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' {}\n",
            shell_word(Path::new(&format!("host: {host}")))
        ),
    );
    let script = lane_script();
    let workspace = body(&script, "workspace");
    let run = first("(?m)^  RUN=\\(env \"\\$RUNNER=([^\"\\n]+)\"", workspace);
    let evidence = lane.path("evidence");
    made(&evidence);
    let library = lane.path("kestrike-0123abcd");
    executable(&library, &format!("{LIBRARY}{OWN}"));
    let later = lane.path("sim_worker-4567");
    executable(
        &later,
        &format!(
            "#!/usr/bin/env bash\nexec bash -c '\n  echo \"record ${{PEAK_RSS_RECORD-None}}, beside $PEAK_RSS_BESIDE\"\n  if [ -v PEAK_RSS_RECORD ]; then\n    [ \"$PEAK_RSS_RECORD\" = \"$EVIDENCE/peak-rss.txt\" ] || exit 97\n    printf %s \"$1\" > \"$PEAK_RSS_RECORD\"\n  fi\n' bash {}\n",
            shell_word(Path::new(PLANTED_ROW))
        ),
    );
    let runner_variable = cut(&script, &["runner_variable"]);
    let invoke = format!(
        "set -eu\n{runner_variable}\nrunner_variable\nread -r -a runner <<< \"{}\"\nexec \"${{runner[@]}}\" \"$1\"",
        &run[1]
    );
    let mut seen = Vec::new();
    for binary in [library, later] {
        let mut bash = lane.command("bash");
        bash.args(["-c", &invoke, "runner"])
            .arg(&binary)
            .current_dir(top())
            .env("EVIDENCE", &evidence)
            .env("PEAK_RSS_RECORD", evidence.join("peak-rss.txt"))
            .env_remove("PEAK_RSS_HOLD")
            .env("PEAK_RSS_BESIDE", "kept");
        let ran = lane.run(bash);
        assert_eq!(
            (ran.code, ran.stderr.as_str()),
            (Some(0), ""),
            "{}: {ran:?}",
            binary.display()
        );
        seen.push(ran.stdout);
    }
    let bound = cut(&script, &["peak_bound"]);
    let mut bash = lane.command("bash");
    bash.current_dir(lane.dir()).args(["-c", &format!(
        "fail() {{ echo \"$1\"; exit 1; }}\nsummary() {{ echo \"$1\"; }}\nLIBRARY_PEAK_MIB=32\nLIBRARY_TREE_PEAK_MIB=256\nUNIT_TEST_PROCESSES=('kestrike-[0-9a-f]+')\n{bound}\npeak_bound\n"
    )]);
    let judged = lane.run(bash);
    assert_eq!(
        (judged.code, judged.stderr.as_str()),
        (Some(1), ""),
        "{judged:?}"
    );
    first(
        r"\Athe library's test process kestrike-0123abcd \(exit 0\) peaked at \d+ MiB resident, above its bound of 32 MiB, and the largest process of its tree at \d+ MiB resident, within that tree's bound of 256 MiB\n\z",
        &judged.stdout,
    );
    assert_eq!(seen, ["", "record None, beside kept\n"]);
}
