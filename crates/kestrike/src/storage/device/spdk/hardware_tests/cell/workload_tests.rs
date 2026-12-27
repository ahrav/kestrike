use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::commands::{LINKS, outside_state};
use super::exercise::WORKLOAD_BYTES;
use super::owner_tests::Scratch;
use super::workload::{admitted, captured};

fn read(state: &Path, path: &Path) -> Result<Vec<u8>, String> {
    admitted(state, path).and_then(|held| captured(&held))
}

fn refused(path: &Path, rule: &str) -> Result<Vec<u8>, String> {
    Err(format!(
        "KESTRIKE_CELL_WORKLOAD: {}: {rule}",
        path.display()
    ))
}

fn placed() -> (Scratch, PathBuf, PathBuf) {
    let scratch = Scratch::new();
    let (state, away) = (scratch.path().join("state"), scratch.path().join("away"));
    std::fs::create_dir_all(state.join("cell-release")).unwrap();
    std::fs::create_dir(&away).unwrap();
    std::fs::write(away.join("workload.json"), b"{}").unwrap();
    (scratch, state, away)
}

#[test]
fn the_walk_refuses_each_route_that_enters_the_state_directory_and_reads_a_file_outside_it() {
    let (scratch, state, away) = placed();
    let at = |name: &str| scratch.path().join(name);
    let absent = read(&at("absent"), &away.join("workload.json")).unwrap_err();
    assert!(absent.starts_with("KESTRIKE_CELL_STATE: "), "{absent}");
    std::fs::write(state.join("workload.json"), b"{}").unwrap();
    symlink(&away, state.join("cell-release/mappings.tmp")).unwrap();
    symlink(state.join("cell-release/mappings.tmp"), at("alias")).unwrap();
    symlink("state/cell-release/mappings.tmp", at("relative")).unwrap();
    symlink("alias/", at("slash")).unwrap();
    symlink(&state, at("into")).unwrap();
    symlink("away", at("plain")).unwrap();
    let within = Err("KESTRIKE_CELL_WORKLOAD: a path outside the state directory".to_owned());
    for route in [
        "state",
        "state/workload.json",
        "into/workload.json",
        "state/cell-release/mappings.tmp/workload.json",
        "alias/workload.json",
        "relative/workload.json",
        "slash/workload.json",
        "state/../away/workload.json",
        "plain/../state/../away/workload.json",
    ] {
        assert_eq!(read(&state, &at(route)), within, "{route}");
        let ruled = outside_state(&state, &[("WORKLOAD", &at(route))]);
        assert_eq!(ruled.map(|()| Vec::new()), within, "{route} by its path");
    }
    for route in [
        "away/workload.json",
        "plain/workload.json",
        "plain/../away/./workload.json",
    ] {
        assert_eq!(read(&state, &at(route)), Ok(b"{}".to_vec()), "{route}");
    }
    let up = std::env::current_dir().unwrap().components().count() - 1;
    let below = away.strip_prefix("/").unwrap().join("workload.json");
    let relative = PathBuf::from("../".repeat(up)).join(below);
    assert!(relative.is_relative());
    assert_eq!(read(&state, &relative), Ok(b"{}".to_vec()));
}

#[test]
fn the_walk_reads_a_regular_file_of_the_bound_at_its_final_name_and_follows_the_bound_of_links() {
    let (scratch, state, away) = placed();
    let at = |name: &str| scratch.path().join(name);
    let held = away.join("workload.json");
    symlink(&held, away.join("linked.json")).unwrap();
    std::fs::create_dir(away.join("dir.json")).unwrap();
    let whole = "KESTRIKE_CELL_WORKLOAD: a regular file of at most 1048576 bytes: the read gave InvalidData";
    let whole: Result<Vec<u8>, String> = Err(whole.to_owned());
    let opened = "a file the command opens at the path's last name, with no link followed there: the open gave";
    let (looped, absent) = (
        format!("{opened} FilesystemLoop"),
        format!("{opened} NotFound"),
    );
    let level = "a path whose every level above its last name is a directory";
    let ended = "a path that ends at its file's name";
    let crossed = "a path that crosses at most 40 symbolic links";
    let mut spelled = held.clone().into_os_string();
    for (case, path, rule) in [
        (
            "a link at the final name",
            away.join("linked.json"),
            Some(looped.as_str()),
        ),
        ("a directory at the final name", away.join("dir.json"), None),
        (
            "an absent name",
            away.join("absent.json"),
            Some(absent.as_str()),
        ),
        (
            "a name below a regular file",
            held.join("workload.json"),
            Some(level),
        ),
        (
            "a path that ends at a parent step",
            away.join(".."),
            Some(ended),
        ),
        (
            "a path that ends behind its final name",
            {
                spelled.push("/.");
                PathBuf::from(&spelled)
            },
            Some(ended),
        ),
    ] {
        let expected = match rule {
            None => whole.clone(),
            Some(rule) => refused(&path, rule),
        };
        assert_eq!(read(&state, &path), expected, "{case}");
    }
    let bound = usize::try_from(WORKLOAD_BYTES).unwrap();
    std::fs::write(&held, vec![b' '; bound]).unwrap();
    assert_eq!(read(&state, &held).map(|bytes| bytes.len()), Ok(bound));
    std::fs::write(&held, vec![b' '; bound + 1]).unwrap();
    assert_eq!(read(&state, &held), whole, "a byte past the bound");
    std::fs::write(&held, b"{}").unwrap();
    symlink("away", at("link-1")).unwrap();
    for link in 2..=LINKS + 1 {
        symlink(format!("link-{}", link - 1), at(&format!("link-{link}"))).unwrap();
    }
    let through = |links: usize| at(&format!("link-{links}")).join("workload.json");
    assert_eq!(read(&state, &through(LINKS)), Ok(b"{}".to_vec()));
    let beyond = through(LINKS + 1);
    assert_eq!(read(&state, &beyond), refused(&beyond, crossed));
    symlink("round", at("round")).unwrap();
    let round = at("round").join("workload.json");
    assert_eq!(read(&state, &round), refused(&round, crossed));
}
