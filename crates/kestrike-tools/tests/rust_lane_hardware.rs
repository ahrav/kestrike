#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use crate::pre_push_checks::push::top;
use crate::rust_lane::fixture::{INIT, git, git_env};
use crate::rust_lane::tool::supervising;
use crate::rust_lane::tree::EVIDENCE_LIMIT;
use crate::rust_lane::{LIMIT, Lane};
use crate::rust_lane_hosts::{new_dir, new_file};

const SCRIPT: &str = "scripts/rust-lane.sh";
const LAUNCHER: &str = "scripts/tool.sh";
const ROLE: &str = concat!(
    "#!/usr/bin/env bash\nset -eu\n",
    "[ \"$#\" -eq 6 ] && [ \"$1 $2 $3\" = 'hardware-lane sweep --artifacts' ] || exit 80\n",
    "[ \"$5\" = --budget-seconds ] && [ \"$6\" = 13800 ] || exit 81\n",
    "artifacts=$(realpath --relative-to=\"$PWD\" -- \"$4\")\n",
    "git rev-parse --absolute-git-dir > evidence/observed-git-dir\n",
    "status=$(mktemp)\n",
    "git --no-optional-locks status --porcelain -z --untracked-files=all > \"$status\"\n",
    "log=missing toolchains=missing\n",
    "while IFS= read -r -d '' entry; do\n",
    "  case $entry in\n",
    "    '?? evidence/hardware.txt') log=listed ;;\n",
    "    '?? evidence/toolchains.txt') toolchains=listed ;;\n",
    "  esac\n",
    "  case $entry in\n",
    "    '?? '\"$artifacts\"/*) ;;\n",
    "    '?? '*) printf 'stray [%s]\\n' \"${entry:3}\"; exit 1 ;;\n",
    "  esac\n",
    "done < \"$status\"\n",
    "[ \"$log:$toolchains\" = listed:listed ] || exit 82\n",
    "printf 'stray []\\n'\n",
);

#[test]
fn the_hardware_step_writes_only_under_the_artifacts_directory_the_roles_accept() {
    let lane = Lane::new();
    for linked in [false, true] {
        let root = lane.path(if linked { "linked-root" } else { "root" });
        new_dir(&root);
        new_dir(&root.join("scripts"));
        new_file(&root.join(SCRIPT), &fs::read(top().join(SCRIPT)).unwrap());
        new_file(&root.join(LAUNCHER), supervising(ROLE).as_bytes());
        git(&lane, &root, &INIT);
        git(&lane, &root, &["add", "--", SCRIPT, LAUNCHER]);
        git(&lane, &root, &["commit", "--quiet", "-m", "lane"]);
        let named = if linked {
            let alias = lane.path("alias");
            std::os::unix::fs::symlink(&root, &alias).unwrap();
            alias
        } else {
            root.clone()
        };
        let evidence = named.join("evidence");
        new_dir(&evidence);
        new_file(&evidence.join("toolchains.txt"), b"installed\n");
        let mut command = lane.lane(&named, Path::new(SCRIPT), &["hardware"]);
        git_env(&mut command);
        command.env("EVIDENCE", &evidence);
        let ran = lane.run(command);
        let path = root
            .strip_prefix(lane.dir())
            .unwrap()
            .join("evidence/hardware.txt");
        let log = lane
            .tree()
            .optional(&path, EVIDENCE_LIMIT)
            .unwrap_or_else(|error| panic!("{ran:?}; {}: {error}", path.display()))
            .unwrap_or_else(|| panic!("{ran:?}; {} is absent", path.display()));
        let log = String::from_utf8(log).expect("the hardware role prints UTF-8");
        assert_eq!(ran.code, Some(0), "{ran:?}\n{log}");
        assert!(log.lines().any(|line| line == "stray []"), "{log}");
        assert_eq!(
            lane.read_path(&root.join("evidence/observed-git-dir")),
            format!(
                "{}\n",
                fs::canonicalize(&root).unwrap().join(".git").display()
            ),
        );
    }
}

#[test]
fn an_inherited_git_dir_leaves_the_other_repository_untouched() {
    let lane = Lane::new();
    let foreign = lane.path("foreign");
    new_dir(&foreign);
    git(&lane, &foreign, &INIT);
    new_file(&foreign.join("foreign.txt"), b"foreign repository\n");
    git(&lane, &foreign, &["add", "--", "foreign.txt"]);
    git(&lane, &foreign, &["commit", "--quiet", "-m", "foreign"]);
    let head = git(&lane, &foreign, &["rev-parse", "HEAD"]);
    let index = lane.bytes(&foreign.join(".git/index"));
    let mut command = lane.command(std::env::current_exe().unwrap());
    command
        .env("GIT_DIR", foreign.join(".git"))
        .arg("--exact")
        .arg(crate::case_id(
            module_path!(),
            "the_hardware_step_writes_only_under_the_artifacts_directory_the_roles_accept",
        ));
    let git_and_lane_commands = 2 * (3 + 1);
    let outer_limit = LIMIT * (git_and_lane_commands + 1);
    let ran = lane.run_within(command, outer_limit);
    assert_eq!(ran.code, Some(0), "{ran:?}");
    assert!(ran.stdout.contains("1 passed; 0 failed"), "{ran:?}");
    assert_eq!(git(&lane, &foreign, &["rev-parse", "HEAD"]), head);
    assert_eq!(
        git(
            &lane,
            &foreign,
            &["--no-optional-locks", "status", "--porcelain"]
        ),
        ""
    );
    assert_eq!(lane.bytes(&foreign.join(".git/index")), index);
}
