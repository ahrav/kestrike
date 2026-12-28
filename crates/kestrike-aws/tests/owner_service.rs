//! The unit file of the owner's supervisor, `kestrike-owner@.service`, read as text: its restart settings, its
//! stop settings, its limits and its one command line. The supervisor restarts an ended owner by its own policy,
//! and the unit restarts an ended supervisor, so a setting that limits the unit's starts would end the retries
//! the policy never ends.

/// The cases stand in a module of their own, so the test inventory names them as cases the target must hold.
mod unit {
    use std::collections::BTreeMap;

    /// The unit file, as the tree holds it beside the binary's crate.
    const UNIT: &str = include_str!("../kestrike-owner@.service");

    /// The settings the unit holds, each once: its section, its key and its value.
    const SETTINGS: [(&str, &str, &str); 13] = [
        ("Unit", "StartLimitIntervalSec", "0"),
        ("Service", "Type", "exec"),
        (
            "Service",
            "ExecStart",
            "/usr/local/bin/kestrike-owner supervise --config /etc/kestrike-owner/%i.conf",
        ),
        ("Service", "Restart", "always"),
        ("Service", "RestartSec", "1"),
        ("Service", "RestartPreventExitStatus", "2 9"),
        ("Service", "KillMode", "control-group"),
        ("Service", "KillSignal", "SIGTERM"),
        ("Service", "TimeoutStopSec", "40"),
        ("Service", "OOMPolicy", "continue"),
        ("Service", "LimitMEMLOCK", "infinity"),
        ("Service", "LimitCORE", "1"),
        ("Service", "UMask", "0077"),
    ];

    /// The keys that describe the unit and place it among the host's units, which state no setting of the
    /// supervisor: the unit holds these and the keys of [`SETTINGS`], and no other key.
    const DESCRIPTIVE: [(&str, &str); 4] = [
        ("Unit", "Description"),
        ("Unit", "Wants"),
        ("Unit", "After"),
        ("Install", "WantedBy"),
    ];

    /// The drain bound of an owner's teardown in seconds, `PATIENCE_US` of the word `run`, which the unit's
    /// stop timeout stands above.
    const TEARDOWN_S: u64 = 30;

    /// The seconds the supervisor's policy states for an incarnation's run behind its last status, and the
    /// status period: the unit's stop timeout and one period stand inside the first.
    const RUN_BEHIND_S: u64 = 42;
    const STATUS_S: u64 = 1;

    /// Each setting of `unit` by its section and key, with every value the key is given. A line is a section
    /// header, a setting, a comment or blank.
    fn settings(unit: &str) -> BTreeMap<(String, String), Vec<String>> {
        let mut found = BTreeMap::<_, Vec<String>>::new();
        let mut section = String::new();
        for line in unit.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(header) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                section = header.to_owned();
                continue;
            }
            let (key, value) = line.split_once('=').expect("a setting holds `=`");
            let key = (section.clone(), key.trim().to_owned());
            found.entry(key).or_default().push(value.trim().to_owned());
        }
        found
    }

    /// What `unit` holds otherwise than the supervisor's unit does: a listed setting that is absent, given
    /// twice or given another value, a key that is neither a listed setting's nor one of [`DESCRIPTIVE`], a
    /// stop timeout at or below the 30 s drain of the owner's teardown, and one that, with a status period,
    /// passes the policy's bound on a run behind its last status. The whole key set is compared, so a key
    /// that limits the unit's starts or its run time, changes what a stop sends or gives the unit an
    /// environment is a finding under whatever name it stands.
    fn judged(unit: &str) -> Vec<String> {
        let found = settings(unit);
        let mut findings = Vec::new();
        for (section, key, value) in SETTINGS {
            let given = found.get(&(section.to_owned(), key.to_owned()));
            if given.map(Vec::as_slice) != Some(&[value.to_owned()]) {
                findings.push(format!(
                    "[{section}] {key} is {given:?}, where the unit states {value}"
                ));
            }
        }
        for (section, key) in found.keys() {
            let pair = (section.as_str(), key.as_str());
            let listed = |(section, key, _): &(&str, &str, &str)| (*section, *key) == pair;
            if !SETTINGS.iter().any(listed) && !DESCRIPTIVE.contains(&pair) {
                findings.push(format!(
                    "[{section}] holds {key}, which the unit leaves out"
                ));
            }
        }
        let stop = found.get(&("Service".to_owned(), "TimeoutStopSec".to_owned()));
        let seconds = |given: &Vec<String>| match &given[..] {
            [value] => value.parse::<u64>().ok(),
            _ => None,
        };
        let seconds = stop.and_then(seconds);
        if !seconds.is_some_and(|seconds| seconds > TEARDOWN_S) {
            findings.push(format!(
                "the stop timeout is not above the {TEARDOWN_S} s drain of the owner's teardown"
            ));
        }
        if !seconds.is_some_and(|seconds| seconds + STATUS_S <= RUN_BEHIND_S) {
            findings.push(format!(
                "the stop timeout and one status period pass the {RUN_BEHIND_S} s of a run behind its last status"
            ));
        }
        findings
    }

    /// The unit holds each of its settings once with the stated value: it starts the supervisor directly,
    /// restarts it after every end but the two statuses that wait for an operator, a second apart and with no
    /// limit on its starts; a stop sends SIGTERM to the control group and waits above the 30 s drain of the
    /// owner's teardown and, with one status period, inside the policy's bound on a run behind its last
    /// status; the memory lock is unlimited and the core limit is 1 byte. It is a template, one instance a
    /// volume, whose command line names the instance's configuration file, and it gives its processes no
    /// environment.
    #[test]
    fn the_unit_file_holds_the_supervisor_s_settings_and_no_limit_on_its_starts() {
        assert_eq!(judged(UNIT), Vec::<String>::new());
        let found = settings(UNIT);
        let sections: Vec<&str> = found.keys().map(|(section, _)| section.as_str()).collect();
        assert!(
            sections
                .iter()
                .all(|section| ["Unit", "Service", "Install"].contains(section))
        );
        let command = &found[&("Service".to_owned(), "ExecStart".to_owned())][0];
        assert_eq!(command.matches("%i").count(), 1, "{command}");
        assert!(
            !UNIT.contains("RUSTFLAGS") && !UNIT.contains("--cfg"),
            "the unit sets no cfg"
        );
    }

    /// Control: a fixture unit that limits its starts, by an interval and a burst, fails the judge on both
    /// lines, and so does one whose stop timeout stands at the drain of the owner's teardown and one whose stop
    /// timeout, with a status period, passes the policy's bound. A fixture unit that gains one key the unit
    /// does not hold fails on that key: a timeout of both the start and the stop, a bound on the run time, and
    /// a start limit's interval under its older name in the service's section. A judge that refused a list of
    /// named keys alone would pass each of the three.
    #[test]
    fn control_a_unit_with_a_start_limit_fails_the_supervisor_s_settings() {
        for added in [
            "TimeoutSec=90",
            "RuntimeMaxSec=86400",
            "StartLimitInterval=10",
        ] {
            let gained = UNIT.replace("[Service]\n", &format!("[Service]\n{added}\n"));
            assert_ne!(gained, UNIT);
            let key = added.split('=').next().expect("a key");
            let finding = format!("[Service] holds {key}, which the unit leaves out");
            assert_eq!(judged(&gained), [finding]);
        }
        let limited = UNIT.replace(
            "StartLimitIntervalSec=0",
            "StartLimitIntervalSec=10\nStartLimitBurst=5",
        );
        assert_ne!(limited, UNIT);
        let findings = [
            "[Unit] StartLimitIntervalSec is Some([\"10\"]), where the unit states 0",
            "[Unit] holds StartLimitBurst, which the unit leaves out",
        ];
        assert_eq!(judged(&limited), findings);
        let short = UNIT.replace("TimeoutStopSec=40", "TimeoutStopSec=30");
        let findings = [
            "[Service] TimeoutStopSec is Some([\"30\"]), where the unit states 40",
            "the stop timeout is not above the 30 s drain of the owner's teardown",
        ];
        assert_eq!(judged(&short), findings);
        let long = UNIT.replace("TimeoutStopSec=40", "TimeoutStopSec=42");
        let findings = [
            "[Service] TimeoutStopSec is Some([\"42\"]), where the unit states 40",
            "the stop timeout and one status period pass the 42 s of a run behind its last status",
        ];
        assert_eq!(judged(&long), findings);
        let stopped = UNIT.replace("OOMPolicy=continue", "OOMPolicy=stop");
        let finding = "[Service] OOMPolicy is Some([\"stop\"]), where the unit states continue";
        assert_eq!(judged(&stopped), [finding]);
        let unstated = UNIT.replace("OOMPolicy=continue\n", "");
        let finding = "[Service] OOMPolicy is None, where the unit states continue";
        assert_eq!(judged(&unstated), [finding]);
        let post = "ExecStopPost=/usr/local/bin/kestrike-owner release --config /etc/kestrike-owner/%i.conf";
        let removing = UNIT.replace("[Service]\n", &format!("[Service]\n{post}\n"));
        let finding = "[Service] holds ExecStopPost, which the unit leaves out";
        assert_eq!(judged(&removing), [finding]);
    }
}
