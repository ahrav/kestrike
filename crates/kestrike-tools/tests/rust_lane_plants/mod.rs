//! A run-local copy of `campaign` keeps the build's bytes when another run replaces the cache entry.
#![cfg(target_os = "linux")]

mod fixture;
mod role;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use kestrike_tools::json::text_sorted;
use regex::Regex;

use crate::rust_lane::scan::document;
use crate::rust_lane_hosts::{new_dir, new_file};
use fixture::{Plants, Settings, store};

#[test]
fn the_plants_lane_leaves_no_copy_of_the_campaign_behind_a_stop() {
    let f = Plants::new(&store(), false);
    let run = f.run(
        Some(&f.score(None)),
        Settings {
            sleep: 120,
            stop: true,
            ..Settings::default()
        },
    );
    run.expect(143);
    assert_eq!(run.read("exit.txt"), "143\n");
    assert_eq!(f.lane.read("campaign-ran"), "#!/bin/sh\n");
    let args = run.args();
    let place = Path::new(&args[1]).parent().unwrap();
    assert_eq!(place.parent().unwrap(), f.lane.path("tmp"));
    assert!(!place.exists());
}

#[test]
fn the_plants_lane_leaves_no_directory_of_the_run_behind_a_copy_that_fails() {
    let f = Plants::new(&store(), false);
    let full = f.lane.path("full");
    new_dir(&full);
    crate::restart::executable(
        &full.join("cp"),
        "#!/bin/sh\nPLANT_OPERAND=\"$2\" plant-role copy-part || exit 64\nexit 1\n",
    );
    let path = std::env::join_paths(
        [full, f.lane.bin()]
            .into_iter()
            .chain(std::env::split_paths(&crate::rust_lane::own_path())),
    )
    .unwrap();
    let run = f.run(
        Some(&f.score(None)),
        Settings {
            env: &[("PATH", Some(&path))],
            ..Settings::default()
        },
    );
    run.expect(1);
    assert!(!f.lane.path("argv").exists());
    let part = f.lane.read(role::PART);
    let written = Regex::new(r"\Atmp/plants\.\w{6}/campaign\z").unwrap();
    assert!(written.is_match(&part), "{part}");
    assert!(
        entries(&f.lane.path("tmp"))
            .iter()
            .all(|name| !name.starts_with("plants."))
    );
    let tmp = f.lane.path("tmp");
    let pattern = Regex::new(&format!(
        r"\Athe copy of \x60campaign\x60 into {}/plants\.\w{{6}} failed\n\z",
        regex::escape(tmp.to_str().unwrap())
    ))
    .unwrap();
    let failure = run.read("failure.txt");
    assert!(pattern.is_match(&failure), "{failure}");
}

#[test]
fn a_role_name_that_runs_no_stand_in_fails_the_lane_before_it_copies_anything() {
    for case in [
        "rust_lane_plants::role::no_such_stand_in",
        "rules_held_twice::the_rule_line_is_no_row",
    ] {
        let f = Plants::new(&store(), false);
        let run = f.run(
            Some(&f.score(None)),
            Settings {
                role_case: Some(case),
                ..Settings::default()
            },
        );
        run.expect(1);
        assert_eq!(
            run.read("failure.txt"),
            "campaign failed; see campaign.txt in the evidence\n",
            "{case}"
        );
        assert_eq!(run.calls(), "", "{case}");
        for name in ["allocated", "argv", "campaign-ran"] {
            assert!(!f.lane.path(name).exists(), "{case}: {name}");
        }
        assert!(
            entries(&f.lane.path("tmp"))
                .iter()
                .all(|name| !name.starts_with("plants.")),
            "{case}"
        );
        let mut direct = f.lane.command(fixture::ROLE);
        f.bind_role(&mut direct);
        direct.arg("toolchain").env("STUB_TEST_CASE", case);
        let refused = f.lane.run(direct);
        assert_eq!(refused.code, Some(64), "{case}: {refused:?}");
        let mut direct = f.lane.command(fixture::ROLE);
        f.bind_role(&mut direct);
        direct.arg("toolchain");
        let ran = f.lane.run(direct);
        assert_eq!(ran.code, Some(0), "{case}: {ran:?}");
        assert_eq!(f.lane.read("toolchain"), "", "{case}");
    }
}

#[test]
fn the_plants_lane_passes_its_settings_and_the_named_plants_to_the_runner() {
    let f = Plants::new(&store(), false);
    let ids = ["r02-missed"];
    let run = f.run(
        Some(&f.score(Some(&ids))),
        Settings {
            ids: &ids,
            env: &[
                ("PLANTS_WORKERS", Some("5".as_ref())),
                ("PLANTS_WORK", Some("/work/run".as_ref())),
            ],
            ..Settings::default()
        },
    );
    run.expect(0);
    assert_eq!(
        run.args()[2..],
        [
            "--workers",
            "5",
            "--work",
            "/work/run",
            "--plant=r02-missed"
        ]
    );
    assert_eq!(
        run.judge()[3..],
        ["--runner-exit=0", "--workers=5", "--plant=r02-missed"]
    );
}

#[test]
fn the_plants_lane_selects_a_plant_whose_name_opens_with_a_dash() {
    let mut records = store();
    records.insert(
        "-odd",
        fixture::updated(
            &records["r02-missed"],
            &[("id", crate::rust_lane::scan::string("-odd"))],
        ),
    );
    let f = Plants::new(&records, false);
    let ids = ["-odd"];
    let run = f.run(
        Some(&f.score(Some(&ids))),
        Settings {
            ids: &ids,
            ..Settings::default()
        },
    );
    run.expect(0);
    assert_eq!(run.args()[4..], ["--plant=-odd"]);
    assert_eq!(run.judge().last().unwrap(), "--plant=-odd");
}

#[test]
fn the_plants_lane_credits_a_score_where_its_evidence_is_the_score_s_directory() {
    let f = Plants::new(&store(), false);
    let place = f.root.join("target/plants");
    fs::create_dir_all(&place).unwrap();
    f.link("evidence", "root/target/plants").unwrap();
    let score = f.score(None);
    let run = f.run(Some(&score), Settings::default());
    run.expect(0);
    assert_eq!(
        text_sorted(&document(&f.lane, &place.join("score.json"))),
        text_sorted(&score)
    );
    assert_eq!(
        run.judge()[0],
        format!("--score={}/score.json", run.evidence.display())
    );
    assert!(!run.evidence.join("failure.txt").exists());
}

#[test]
fn the_plants_lane_is_red_where_the_judge_credits_no_score() {
    for (code, reason, judge_exit, refusal) in [
        (
            3,
            "r02-missed: the proof's record is missing",
            0,
            "r02-missed: the proof's record is missing",
        ),
        (
            0,
            "",
            2,
            "the judge read no score it could judge; see score.json",
        ),
    ] {
        let f = Plants::new(&store(), false);
        let run = f.run(
            Some(&f.score(None)),
            Settings {
                code,
                reason,
                judge_exit,
                ..Settings::default()
            },
        );
        run.expect(1);
        assert_eq!(
            run.read("failure.txt"),
            format!("the plant score is not credited: {refusal}\n")
        );
        assert_eq!(run.read("exit.txt"), format!("{code}\n"));
        assert!(run.judge().contains(&format!("--runner-exit={code}")));
    }
}

#[test]
fn the_plants_lane_judges_no_score_of_an_earlier_run() {
    for code in [0, 2, 4] {
        let f = Plants::new(&store(), false);
        f.run(Some(&f.score(None)), Settings::default()).expect(0);
        let checkout_score = f.root.join("target/plants/score.json");
        assert!(checkout_score.exists());
        f.lane.tree().remove(Path::new("judge")).unwrap();
        let run = f.run(
            None,
            Settings {
                code,
                ..Settings::default()
            },
        );
        run.expect(1);
        assert_eq!(
            run.read("failure.txt"),
            format!("the plant runner exited {code} and wrote no score; see runner-err.txt\n")
        );
        assert!(!run.evidence.join("score.json").exists());
        assert!(!checkout_score.exists());
        assert!(!f.lane.path("judge").exists());
    }
}

#[test]
fn the_plants_lane_keeps_no_evidence_of_an_earlier_run_beside_a_build_that_fails() {
    let f = Plants::new(&store(), false);
    let score = f.score(None);
    let run = f.run(Some(&score), Settings::default());
    run.expect(0);
    for name in ["score.json", "exit.txt", "runner.txt", "runner-err.txt"] {
        assert!(run.evidence.join(name).exists(), "{name}");
    }
    let run = f.run(
        Some(&score),
        Settings {
            build_exit: 101,
            ..Settings::default()
        },
    );
    run.expect(1);
    assert_eq!(
        run.read("failure.txt"),
        "campaign failed; see campaign.txt in the evidence\n"
    );
    assert_eq!(
        entries(&run.evidence),
        ["campaign.txt", "commit.txt", "failure.txt", "pins.txt"]
    );
    assert!(!f.root.join("target/plants/score.json").exists());
}

#[test]
fn the_plants_lane_keeps_no_summary_of_an_earlier_run_where_the_summary_is_the_evidence_s_own() {
    let f = Plants::new(&store(), false);
    let score = f.score(None);
    f.run(
        Some(&score),
        Settings {
            own_summary: true,
            ..Settings::default()
        },
    )
    .expect(0);
    let run = f.run(
        Some(&score),
        Settings {
            build_exit: 101,
            own_summary: true,
            ..Settings::default()
        },
    );
    run.expect(1);
    assert_eq!(
        run.read("summary.md"),
        concat!(
            "- this lane credits no obligation record; a miss is one sample of one archive's seeds, and its cause is the store's own\n",
            "- red: campaign failed; see campaign.txt in the evidence\n",
        )
    );
    f.run(Some(&score), Settings::default()).expect(0);
    let named = f.lane.read("summary.md");
    f.run(Some(&score), Settings::default()).expect(0);
    assert_eq!(f.lane.read("summary.md"), named.repeat(2));
}

#[test]
fn the_plants_lane_fails_at_the_runner_s_deadline_and_on_a_campaign_that_does_not_build() {
    let f = Plants::new(&store(), true);
    let run = f.run(
        Some(&f.score(None)),
        Settings {
            sleep: 5,
            ..Settings::default()
        },
    );
    run.expect(1);
    assert_eq!(run.read("exit.txt"), "124\n");
    assert_eq!(
        run.read("failure.txt"),
        "the plant runner reached its 210-minute deadline; see runner-err.txt\n"
    );
    let f = Plants::new(&store(), false);
    let run = f.run(
        Some(&f.score(None)),
        Settings {
            build_exit: 101,
            ..Settings::default()
        },
    );
    run.expect(1);
    assert_eq!(
        run.read("failure.txt"),
        "campaign failed; see campaign.txt in the evidence\n"
    );
    assert!(!f.lane.path("argv").exists());
}

fn link_outside(f: &Plants, link: &str) -> String {
    let behind = if link == "target" {
        "outside/plants/score.json"
    } else {
        "outside/score.json"
    };
    f.lane.tree().parent(Path::new(behind), true).unwrap();
    f.link(&format!("root/{link}"), "outside").unwrap();
    behind.to_owned()
}

fn link_to_other_score(f: &Plants, link: &str) -> String {
    let kept = link_outside(f, link);
    let (parent, leaf) = f.lane.tree().parent(Path::new(&kept), false).unwrap();
    parent.create(&leaf, b"kept\n").unwrap();
    kept
}

#[test]
fn an_evidence_path_that_leaves_the_fixture_is_refused_before_the_lane_starts() {
    let f = Plants::new(&store(), false);
    let sibling = crate::rust_lane::Lane::new();
    let name = sibling.dir().file_name().unwrap().to_str().unwrap();
    let absolute = sibling.path("evidence");
    symlink(sibling.dir(), f.lane.path("out")).unwrap();
    symlink(sibling.path("absent"), f.lane.path("dangling")).unwrap();
    let kept = entries(sibling.dir());
    for (escape, lexical) in [
        (format!("../{name}/evidence").as_str(), true),
        (format!("evidence/../../{name}/evidence").as_str(), true),
        (absolute.to_str().unwrap(), true),
        ("", true),
        ("out/evidence", false),
        ("out", false),
        ("dangling", false),
        ("dangling/evidence", false),
    ] {
        assert_eq!(f.inside(escape).is_err(), lexical, "{escape:?}");
        assert!(f.evidence_path(escape).is_err(), "accepted {escape:?}");
        for read in [false, true] {
            let settings = Settings {
                evidence: (!read).then_some(escape),
                read_evidence: read.then_some(escape),
                ..Settings::default()
            };
            let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                f.run(Some(&f.score(None)), settings).expect(0);
            }));
            assert!(started.is_err(), "the lane ran with {escape:?}");
        }
        assert_eq!(entries(sibling.dir()), kept, "{escape:?}");
        assert!(!f.lane.path("evidence").exists(), "{escape:?}");
        assert_eq!(f.calls().unwrap(), "", "{escape:?}");
    }
    f.link("within", "root").unwrap();
    for inside in [
        "root/target/plants",
        "within/target/plants",
        "absent/evidence",
    ] {
        assert_eq!(
            f.evidence_path(inside).unwrap(),
            f.lane.path(inside),
            "{inside}"
        );
    }
}

#[test]
fn the_plants_lane_removes_no_score_behind_a_linked_score_directory() {
    for link in ["target/plants", "target"] {
        for named in [false, true] {
            let f = Plants::new(&store(), false);
            let kept = link_to_other_score(&f, link);
            let behind = kept.strip_suffix("/score.json").unwrap();
            let run = f.run(
                Some(&f.score(None)),
                Settings {
                    evidence: named.then_some("root/target/plants"),
                    read_evidence: named.then_some(behind),
                    ..Settings::default()
                },
            );
            run.expect(1);
            assert_eq!(
                run.read("failure.txt"),
                format!(
                    "{link} is a link; the score's directory must be a directory of the checkout\n"
                )
            );
            assert_eq!(f.lane.read(&kept), "kept\n");
            assert!(!f.lane.path("argv").exists());
            assert_eq!(run.calls(), "");
        }
    }
}

#[test]
fn the_plants_lane_keeps_no_evidence_of_an_earlier_run_beside_a_link_it_refuses() {
    for link in ["target/plants", "target"] {
        let f = Plants::new(&store(), false);
        let score = f.score(None);
        let run = f.run(Some(&score), Settings::default());
        run.expect(0);
        assert_eq!(
            entries(&run.evidence),
            [
                "campaign.txt",
                "commit.txt",
                "exit.txt",
                "pins.txt",
                "runner-err.txt",
                "runner.txt",
                "score.json"
            ]
        );
        f.remove(link);
        let kept = link_to_other_score(&f, link);
        fs::remove_file(f.lane.path("argv")).unwrap();
        let run = f.run(Some(&score), Settings::default());
        run.expect(1);
        assert_eq!(entries(&run.evidence), ["failure.txt"]);
        assert_eq!(
            run.read("failure.txt"),
            format!(
                "{link} is a link; the score's directory must be a directory of the checkout\n"
            )
        );
        assert_eq!(f.lane.read(&kept), "kept\n");
        assert!(!f.lane.path("argv").exists());
    }
}

fn entries(path: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn the_plants_lane_runs_the_store_with_the_head_s_campaign_and_credits_its_score() {
    let f = Plants::new(&store(), false);
    let score = f.score(None);
    let run = f.run(Some(&score), Settings::default());
    run.expect(0);
    let cache = run.cache();
    assert!(
        cache.starts_with(f.lane.path("home/.cache/kestrike-target")),
        "{}",
        cache.display()
    );
    let args = run.args();
    assert_eq!(args[0], "--campaign");
    assert_eq!(Path::new(&args[1]).file_name().unwrap(), "campaign");
    assert_eq!(args[2..], ["--workers", "28"]);
    assert_eq!(
        f.lane.read("campaign-ran"),
        f.lane.read_path(&cache.join("debug/campaign"))
    );
    assert_eq!(f.lane.read("toolchain"), "1.99.0\n");
    assert_eq!(run.read("exit.txt"), "0\n");
    assert_eq!(
        text_sorted(&document(&f.lane, &run.evidence.join("score.json"))),
        text_sorted(&score)
    );
    assert_eq!(
        run.read("runner.txt"),
        format!("1 of 2 plants at commit {}\n", f.head)
    );
    assert!(
        run.read("pins.txt")
            .contains("- plant runner: 28 workers, deadline 210 minutes\n")
    );
    assert!(!run.evidence.join("failure.txt").exists());
    assert_eq!(
        run.judge(),
        [
            format!("--score={}/score.json", run.evidence.display()),
            "--work=/work/made".into(),
            format!("--summary={}", f.lane.path("summary.md").display()),
            "--runner-exit=0".into(),
            "--workers=28".into()
        ]
    );
}

#[test]
fn the_plants_lane_hands_the_runner_a_copy_of_the_campaign_it_built_in_a_directory_of_the_run_s_own()
 {
    let directory_name = Regex::new(r"\Aplants\.\w{6}\z").unwrap();
    for (variable, code, cut) in [
        (Some("RUNNER_TEMP"), 0, false),
        (Some("TMPDIR"), 3, false),
        (None, 0, true),
    ] {
        let f = Plants::new(&store(), cut);
        let place = f.lane.path("place");
        new_dir(&place);
        let reason = if code == 0 {
            String::new()
        } else {
            format!("the plant runner exited {code}")
        };
        let temp = [
            (
                "RUNNER_TEMP",
                (variable == Some("RUNNER_TEMP")).then_some(place.as_os_str()),
            ),
            (
                "TMPDIR",
                (variable == Some("TMPDIR")).then_some(place.as_os_str()),
            ),
        ];
        let run = f.run(
            Some(&f.score(None)),
            Settings {
                code,
                sleep: if cut { 5 } else { 0 },
                rebuilt: Some("another head's build\n"),
                reason: &reason,
                env: &temp,
                ..Settings::default()
            },
        );
        run.expect(i32::from(code != 0 || cut));
        assert_eq!(f.lane.read("campaign-ran"), "#!/bin/sh\n");
        assert_eq!(
            f.lane.read_path(&run.cache().join("debug/campaign")),
            "another head's build\n"
        );
        let args = run.args();
        let handed = Path::new(&args[1]);
        assert_eq!(
            (
                args[0].as_str(),
                handed.file_name().unwrap().to_str().unwrap()
            ),
            ("--campaign", "campaign")
        );
        let parent = handed.parent().unwrap();
        let expected = if variable.is_none() {
            assert_eq!(f.lane.read("fallback-template"), "/tmp/plants.XXXXXX\n");
            f.lane.path("fallback")
        } else {
            place
        };
        assert_eq!(parent.parent().unwrap(), expected);
        assert!(directory_name.is_match(parent.file_name().unwrap().to_str().unwrap()));
        assert!(!parent.exists());
    }
}

/// The real runner cannot start a campaign that its owner may not execute, so the handoff refuses
/// one: a copy that drops the execute bit of the built campaign fails the lane.
#[test]
fn a_copy_of_the_campaign_without_its_execute_bit_fails_the_handoff() {
    let copy = "  cp \"$CARGO_TARGET_DIR/debug/campaign\" \"$run/campaign\" \\\n";
    let plain =
        "  cp --no-preserve=mode \"$CARGO_TARGET_DIR/debug/campaign\" \"$run/campaign\" \\\n";
    let f = Plants::with_swaps(&store(), &[(copy, plain)]);
    let run = f.run(Some(&f.score(None)), Settings::default());
    run.expect(1);
    assert!(!f.lane.path("campaign-ran").exists());
    assert_eq!(run.read("exit.txt"), "64\n");
    let refusal = "handoff: the file gives its owner no execute permission";
    let reported = run.read("runner-err.txt");
    assert!(reported.contains(refusal), "{reported}");
    let built = f
        .lane
        .dir()
        .join(role::expected_cache(f.lane.dir()))
        .join("debug/campaign");
    let mode = fs::metadata(&built).unwrap().permissions().mode();
    assert_eq!(
        mode & 0o777,
        0o755,
        "the fixture's campaign keeps the build's mode"
    );
}

#[test]
fn a_plants_build_refuses_an_inherited_target_before_writing() {
    let outside = crate::rust_lane::Lane::new();
    let target = outside.path("neighbor");
    new_dir(&target);
    let f = Plants::with_swaps(
        &store(),
        &[(
            "  export CARGO_TARGET_DIR=\"$HOME/.cache/kestrike-target/$CACHE_KEY-$CHECKOUT_KEY${1:+-$1}\"\n",
            "  :\n",
        )],
    );
    for sentinel in [false, true] {
        let kept = target.join("debug/campaign");
        if sentinel {
            new_dir(kept.parent().unwrap());
            new_file(&kept, b"neighbor campaign\n");
        }
        let run = f.run(
            None,
            Settings {
                env: &[("CARGO_TARGET_DIR", Some(target.as_os_str()))],
                ..Settings::default()
            },
        );
        run.expect(1);
        assert!(run.read("campaign.txt").contains("unexpected operand"));
        assert!(
            run.calls()
                .contains(&format!("target={}", target.display()))
        );
        if sentinel {
            assert_eq!(outside.read_path(&kept), "neighbor campaign\n");
        } else {
            assert!(!kept.parent().unwrap().exists());
        }
    }
    for target in [None, Some(std::ffi::OsStr::new(""))] {
        let run = f.run(
            None,
            Settings {
                env: &[("CARGO_TARGET_DIR", target)],
                ..Settings::default()
            },
        );
        run.expect(1);
        assert!(
            run.read("campaign.txt")
                .contains("CARGO_TARGET_DIR is missing")
        );
    }
}

fn plant_role(f: &Plants, operation: &str) -> std::process::Command {
    let mut cmd = f.lane.command(std::env::current_exe().unwrap());
    f.bind_role(&mut cmd);
    cmd.args(["--exact", role::RUN, "--nocapture"])
        .env("STUB_PLANT_ROLE", operation);
    cmd
}

#[test]
fn a_plant_role_refuses_a_missing_or_foreign_token_and_a_tree_of_another_identity() {
    let f = Plants::new(&store(), false);
    let other = crate::rust_lane::Lane::new();
    let role = || {
        let mut cmd = plant_role(&f, "score");
        cmd.env("STUB_SCORE", "written");
        cmd
    };
    let mut no_token = role();
    no_token.env_remove("STUB_PLANT_TOKEN");
    let mut foreign_token = role();
    foreign_token.env("STUB_PLANT_TOKEN", crate::rust_lane::marker());
    let mut no_identity = role();
    no_identity.env_remove("STUB_TREE_ID");
    let mut other_tree = role();
    other_tree.env("STUB_TREE", other.tree().for_child());
    let mut other_fixture = role();
    other_fixture.env("STUB_FIXTURE", other.dir());
    for (cmd, refusal) in [
        (no_token, "STUB_PLANT_TOKEN is missing"),
        (foreign_token, "the role's token is not the held tree's"),
        (no_identity, "STUB_TREE_ID is missing"),
        (other_tree, "directory is not the held tree"),
        (
            other_fixture,
            "STUB_FIXTURE: directory is not the held tree",
        ),
    ] {
        let run = f.lane.run(cmd);
        assert_eq!(run.code, Some(101), "{refusal}: {run:?}");
        assert!(run.stderr.contains(refusal), "{refusal}: {run:?}");
        assert!(!f.root.join("target").exists(), "{refusal}");
        assert!(!other.path("root").exists(), "{refusal}");
    }
    let run = f.lane.run(role());
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(
        f.lane.read_path(&f.root.join("target/plants/score.json")),
        "written"
    );
}

#[test]
fn plant_writers_and_handoff_refuse_paths_outside_their_owned_entries() {
    let f = Plants::new(&store(), false);
    let file = f.lane.path("tmp/campaign");
    new_file(&file, b"run copy");
    new_file(&f.lane.path("allocated"), b"tmp/campaign");
    let outside = f.lane.path("outside");
    new_dir(&outside);
    let kept = outside.join("campaign");
    new_file(&kept, b"kept");
    let mut cmd = plant_role(&f, "copy-part");
    cmd.env("PLANT_OPERAND", &kept);
    let copy = f.lane.run(cmd);
    assert_eq!(copy.code, Some(101), "{copy:?}");
    assert!(copy.stderr.contains("unexpected operand"), "{copy:?}");
    assert_eq!(f.lane.read_path(&kept), "kept");

    let mut cmd = plant_role(&f, "handoff");
    cmd.env("PLANT_OPERAND", &kept);
    let handoff = f.lane.run(cmd);
    assert_eq!(handoff.code, Some(101), "{handoff:?}");
    assert!(handoff.stderr.contains("unexpected operand"), "{handoff:?}");
    assert!(!f.lane.path("campaign-ran").exists());

    let mut cmd = plant_role(&f, "handoff");
    cmd.env("PLANT_OPERAND", &file)
        .env("STUB_REBUILT", "replacement")
        .env("CARGO_TARGET_DIR", &outside);
    let rebuild = f.lane.run(cmd);
    assert_eq!(rebuild.code, Some(101), "{rebuild:?}");
    assert!(rebuild.stderr.contains("unexpected operand"), "{rebuild:?}");
    assert!(!outside.join("debug").exists());
    assert!(!f.lane.path("campaign-ran").exists());

    fs::remove_file(&file).unwrap();
    symlink(&kept, &file).unwrap();
    fs::set_permissions(&kept, fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = plant_role(&f, "handoff");
    cmd.env("PLANT_OPERAND", &file);
    let linked = f.lane.run(cmd);
    assert_eq!(linked.code, Some(101), "{linked:?}");
    assert!(linked.stderr.contains("(os error 40)"), "{linked:?}");
    assert!(!f.lane.path("campaign-ran").exists());
    fs::remove_file(&file).unwrap();
    new_file(&file, &[0; 4097]);
    let mut cmd = plant_role(&f, "handoff");
    cmd.env("PLANT_OPERAND", &file);
    let large = f.lane.run(cmd);
    assert_eq!(large.code, Some(101), "{large:?}");
    assert!(
        large.stderr.contains("expected a bounded regular file"),
        "{large:?}"
    );
    assert!(!f.lane.path("campaign-ran").exists());
}

#[test]
fn the_score_writer_refuses_links_and_an_existing_score() {
    for link in [Some("target"), Some("target/plants"), None] {
        let f = Plants::new(&store(), false);
        let (place, refusal) = match link {
            Some(link) => (link_outside(&f, link), libc::ELOOP),
            None => {
                f.write("target/plants/score.json", "kept\n");
                ("root/target/plants/score.json".to_owned(), libc::EEXIST)
            }
        };
        let mut cmd = plant_role(&f, "score");
        cmd.env("STUB_SCORE", "replacement");
        let run = f.lane.run(cmd);
        assert_eq!(run.code, Some(101), "{link:?}: {run:?}");
        let cause = format!("(os error {refusal})");
        assert!(run.stderr.contains(&cause), "{link:?}: {run:?}");
        if link.is_some() {
            assert!(!f.lane.path(&place).exists(), "{link:?}");
            assert!(f.lane.path(&place).parent().unwrap().is_dir(), "{link:?}");
        } else {
            assert_eq!(f.lane.read(&place), "kept\n");
        }
    }
}

#[test]
fn the_plants_allocator_refuses_a_linked_parent_and_a_different_template() {
    let f = Plants::new(&store(), false);
    let outside = f.lane.path("outside");
    new_dir(&outside);
    let link = f.lane.path("link");
    symlink(&outside, &link).unwrap();
    let mut cmd = plant_role(&f, "allocate");
    cmd.env("STUB_TEMPLATE", f.lane.path("tmp/plants.XXXXXX"))
        .env("PLANT_OPERAND", outside.join("plants.XXXXXX"));
    let wrong = f.lane.run(cmd);
    assert_eq!(wrong.code, Some(101), "{wrong:?}");
    assert!(wrong.stderr.contains("unexpected operand"), "{wrong:?}");
    let mut cmd = plant_role(&f, "allocate");
    let operand = link.join("plants.XXXXXX");
    cmd.env("STUB_TEMPLATE", &operand)
        .env("PLANT_OPERAND", &operand);
    let linked = f.lane.run(cmd);
    assert_eq!(linked.code, Some(101), "{linked:?}");
    assert!(entries(&outside).is_empty());
    assert!(!f.lane.path("allocated").exists());
}

#[test]
fn both_build_and_rebuild_refuse_a_replacement_for_the_held_campaign() {
    let f = Plants::new(&store(), false);
    let cache = f.lane.dir().join(role::expected_cache(f.lane.dir()));
    let mut build = plant_role(&f, "build");
    build
        .env("CARGO_TARGET_DIR", &cache)
        .env("PLANT_LOG", "build record\n");
    let run = f.lane.run(build);
    assert_eq!(run.code, Some(0), "{run:?}");
    let campaign = cache.join("debug/campaign");
    let original = cache.join("debug/original");
    fs::rename(&campaign, &original).unwrap();
    new_file(&campaign, b"replacement inode");
    let mut build = plant_role(&f, "build");
    build
        .env("CARGO_TARGET_DIR", &cache)
        .env("PLANT_LOG", "another build\n");
    let run = f.lane.run(build);
    assert_eq!(run.code, Some(101), "{run:?}");
    assert!(
        run.stderr.contains("entry is not the held private file"),
        "{run:?}"
    );
    assert_eq!(f.lane.read_path(&campaign), "replacement inode");
    let copy = f.lane.path("tmp/campaign");
    new_file(&copy, b"handed copy");
    new_file(&f.lane.path("allocated"), b"tmp/campaign");
    let mut handoff = plant_role(&f, "handoff");
    handoff
        .env("PLANT_OPERAND", &copy)
        .env("CARGO_TARGET_DIR", &cache)
        .env("STUB_REBUILT", "new bytes");
    let run = f.lane.run(handoff);
    assert_eq!(run.code, Some(101), "{run:?}");
    assert!(
        run.stderr.contains("entry is not the held private file"),
        "{run:?}"
    );
    assert_eq!(f.lane.read_path(&campaign), "replacement inode");
    assert_eq!(f.lane.read_path(&original), "#!/bin/sh\n");
    assert!(!f.lane.path("campaign-ran").exists());
}

#[test]
fn the_build_and_the_fixture_s_reader_refuse_a_replacement_for_the_held_cargo_log() {
    let f = Plants::new(&store(), false);
    let cache = f.lane.dir().join(role::expected_cache(f.lane.dir()));
    let build = |record: &str| {
        let mut build = plant_role(&f, "build");
        build
            .env("CARGO_TARGET_DIR", &cache)
            .env("PLANT_LOG", record);
        f.lane.run(build)
    };
    let run = build("first build\n");
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(f.calls().unwrap(), "first build\n");
    let log = f.lane.path(role::CALLS);
    let original = f.lane.path("original-calls");
    fs::rename(&log, &original).unwrap();
    assert!(f.calls().is_err(), "read a missing log");
    new_file(&log, b"replacement log\n");
    let campaign = cache.join("debug/campaign");
    fs::write(&campaign, "kept campaign\n").unwrap();
    let run = build("second build\n");
    assert_eq!(run.code, Some(101), "{run:?}");
    assert!(
        run.stderr.contains("entry is not the held private file"),
        "{run:?}"
    );
    assert!(f.calls().is_err(), "read a replaced log");
    assert_eq!(f.lane.read_path(&log), "replacement log\n");
    assert_eq!(f.lane.read_path(&original), "first build\n");
    assert_eq!(f.lane.read_path(&campaign), "kept campaign\n");
    fs::remove_file(&log).unwrap();
    fs::rename(&original, &log).unwrap();
    assert_eq!(f.calls().unwrap(), "first build\n");
}

#[test]
fn handoff_keeps_non_utf8_bytes_in_a_fixture_path() {
    use std::os::unix::ffi::OsStrExt;
    let f = Plants::new(&store(), false);
    let relative = std::ffi::OsStr::from_bytes(b"tmp/campaign-\xff");
    let file = f.lane.dir().join(relative);
    new_file(&file, b"handed copy");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    new_file(&f.lane.path("allocated"), relative.as_encoded_bytes());
    let mut handoff = plant_role(&f, "handoff");
    handoff.env("PLANT_OPERAND", &file);
    let run = f.lane.run(handoff);
    assert_eq!(run.code, Some(0), "{run:?}");
    assert_eq!(f.lane.read("campaign-ran"), "handed copy");
}
