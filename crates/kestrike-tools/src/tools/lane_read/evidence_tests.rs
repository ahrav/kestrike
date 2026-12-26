use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Kind, Reader, Refusal, physical};
use crate::environ::Environ;
use crate::paths::tests::Scratch;

const LEAD: &str = "a lane writes and removes its records under EVIDENCE";
const WHOSE: &str = "whose records a lane writes and removes";
const LIMIT: Duration = Duration::from_secs(30);

fn made(path: &Path) -> PathBuf {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path.to_path_buf()
}

fn environ(bin: &Path) -> Environ {
    let path = format!("{}:/usr/bin:/bin", bin.display());
    vec![
        ("PATH".into(), path.into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
    ]
}

fn judged(bin: &Path, evidence: &Path, limit: Duration) -> (Option<String>, String) {
    let environ = environ(bin);
    let mut reader = Reader {
        environ: &environ,
        top: Path::new("/"),
        limit,
        said: Vec::new(),
    };
    let refusal = reader.judged(Kind::Lane, evidence, None);
    let said = String::from_utf8_lossy(&reader.said).into_owned();
    let sentence = refusal.map(|Refusal { sentence, recorded }| {
        assert!(!recorded, "{sentence}");
        sentence
    });
    (sentence, said)
}

fn repository(top: &Path, bare: bool) {
    let mut init = Command::new("git");
    init.args(["init", "--quiet", "--template="]);
    if bare {
        init.arg("--bare");
    }
    let made = init.arg(top).output().expect("git starts");
    assert!(made.status.success(), "{made:?}");
}

fn stand_in(bin: &Path, body: &str) {
    let git = made(bin).join("git");
    fs::write(&git, format!("#!/bin/sh\n{body}\n")).expect("the stand-in is written");
    fs::set_permissions(&git, Permissions::from_mode(0o700)).expect("the stand-in is executable");
}

#[test]
fn a_directory_outside_every_repository_passes_with_its_last_steps_missing() {
    let scratch = Scratch::new("evidence-plain");
    let bin = made(&scratch.0.join("bin"));
    let held = made(&scratch.0.join("held"));
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    let absent = held.join("not/made");
    assert_eq!(judged(&bin, &absent, LIMIT), (None, String::new()));
    assert_eq!(physical(&absent), Some(absent.clone()));
    assert!(!absent.exists() && !held.join("not").exists());
}

#[test]
fn a_lane_s_evidence_at_or_under_a_git_directory_is_refused() {
    let scratch = Scratch::new("evidence-git");
    let bin = made(&scratch.0.join("bin"));
    let tree = scratch.0.join("tree");
    repository(&tree, false);
    let heads = tree.join(".git/refs/heads");
    let (refusal, _) = judged(&bin, &heads, LIMIT);
    let named = format!(
        "{LEAD}, and {} stands in a directory named .git",
        heads.display()
    );
    assert_eq!(refusal, Some(named));
    let bare = scratch.0.join("bare");
    repository(&bare, true);
    for under in ["", "refs/heads", "refs/heads/not/made"] {
        let held = bare.join(under);
        let (refusal, _) = judged(&bin, &held, LIMIT);
        let shaped = format!(
            "{LEAD}, and {} stands in the Git directory {}",
            held.display(),
            bare.display()
        );
        assert_eq!(refusal, Some(shaped), "{under}");
    }
    assert_eq!(judged(&bin, &tree.join("evidence"), LIMIT).0, None);
}

#[test]
fn a_lane_s_evidence_under_the_directory_git_names_at_a_work_tree_is_refused() {
    let scratch = Scratch::new("evidence-named");
    let bin = scratch.0.join("bin");
    let tree = made(&scratch.0.join("tree"));
    fs::write(tree.join(".git"), "gitdir: elsewhere\n").expect("the entry is written");
    let store = made(&tree.join("store"));
    let held = store.join("held");
    let other = made(&scratch.0.join("other"));
    let answer = |git_dir: &Path, common: &Path| {
        format!(
            "case \" $* \" in *' --git-dir '*) echo '{}' ;; *) echo '{}' ;; esac",
            git_dir.display(),
            common.display()
        )
    };
    for (git_dir, common, name) in [
        (&store, &other, "Git directory"),
        (&other, &store, "common directory"),
    ] {
        stand_in(&bin, &answer(git_dir, common));
        let sentence = format!(
            "{LEAD}, and {} stands in the {name} {}",
            held.display(),
            store.display()
        );
        assert_eq!(judged(&bin, &held, LIMIT).0, Some(sentence), "{name}");
    }
    stand_in(&bin, &answer(&other, &other));
    assert_eq!(judged(&bin, &held, LIMIT), (None, String::new()));
    let unnamed = |word: &str| {
        format!(
            "git rev-parse {word} could not name a directory at {} for {}, {WHOSE}",
            tree.display(),
            held.display()
        )
    };
    for (body, word) in [
        ("echo 'fatal: no repository' >&2; exit 128", "--git-dir"),
        ("echo relative", "--git-dir"),
        ("exit 0", "--git-dir"),
        (
            &*format!(
                "case \" $* \" in *' --git-dir '*) echo '{}' ;; *) echo /absent/x ;; esac",
                other.display()
            ),
            "--git-common-dir",
        ),
    ] {
        stand_in(&bin, body);
        assert_eq!(judged(&bin, &held, LIMIT).0, Some(unnamed(word)), "{body}");
    }
    stand_in(&bin, "exec sleep 30");
    let (refusal, said) = judged(&bin, &held, Duration::from_millis(200));
    assert_eq!(refusal, Some(unnamed("--git-dir")));
    assert_eq!(said, "lane-read: git did not end within 0.2 seconds\n");
}
