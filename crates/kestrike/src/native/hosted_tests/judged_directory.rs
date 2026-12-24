use std::cell::RefCell;
use std::os::unix::fs::symlink;

use super::super::hosted::runtime::{Rig, public};
use super::super::hosted::{Config, ConfigError, HEARD, WALKED, checked};
use super::super::watchdog::Supervisor;
use super::*;

const STOPPED: &str = "native::hosted_tests::judged_directory::a_stop_reads_the_records_of_the_directory_its_walk_judged";

fn behind_the_walk_of(path: &Path, act: impl FnOnce() + 'static) {
    let (path, mut act) = (path.to_owned(), Some(act));
    WALKED.set(Some(Box::new(move |walked: &Path| {
        if walked == path
            && let Some(act) = act.take()
        {
            act();
        }
    })));
}

fn private_dir(path: &Path) {
    let mut private = std::fs::DirBuilder::new();
    private.mode(0o700).create(path).unwrap();
}

fn replaced(path: &Path) -> PathBuf {
    let aside = path.with_extension("aside");
    std::fs::rename(path, &aside).unwrap();
    private_dir(path);
    aside
}

fn retargeted(link: &Path, target: &Path) {
    let staged = link.with_extension("next");
    symlink(target, &staged).unwrap();
    std::fs::rename(&staged, link).unwrap();
}

fn linked(root: &Path, path: &Path) -> (PathBuf, PathBuf) {
    let (first, second) = (root.join("first"), root.join("second"));
    std::fs::rename(path, &first).unwrap();
    symlink(&first, path).unwrap();
    private_dir(&second);
    (first, second)
}

fn place(directory: &Path) -> (u64, u64) {
    let entry = std::fs::metadata(directory).unwrap();
    (entry.dev(), entry.ino())
}

fn led_elsewhere(path: &Path, judged: &Path, named: &Path) -> String {
    let ((judged_dev, judged_ino), (named_dev, named_ino)) = (place(judged), place(named));
    format!(
        "{path:?} came to lead to another directory between this step's walk of the path and its lock: the walk judged inode {judged_ino} of device {judged_dev:#x}, and the path leads to inode {named_ino} of device {named_dev:#x}"
    )
}

fn planted(tag: &str) -> [(String, Vec<u8>); 2] {
    ["end", "ready"].map(|name| {
        let record = format!("format=1\nword=serve\nrun={tag}-{name}\n");
        (name.to_owned(), record.into_bytes())
    })
}

fn plant_in(directory: &Path, tag: &str) {
    for (name, record) in planted(tag) {
        std::fs::write(directory.join(name), record).unwrap();
    }
}

fn records(directory: &Path) -> Vec<(String, Vec<u8>)> {
    let lock = |(name, _): &(String, Vec<u8>)| name != "bind.lock";
    files(directory).into_iter().filter(lock).collect()
}

fn free_lock(directory: &Path) -> bool {
    OwnerLock::acquire(directory).map(drop).is_ok()
}

#[test]
fn a_start_refuses_a_directory_replaced_between_its_walk_and_its_lock() {
    let _live = Live::enter();
    for (step, one, bound) in [
        ("serve", false, false),
        ("serve", false, true),
        ("serve", true, false),
        ("start-fail", false, false),
        ("start-fail", false, true),
        ("start-fail", true, false),
    ] {
        let what = format!("{step}, one directory: {one}, the mappings' directory: {bound}");
        let client = Client::new(step, one);
        client.went_on(&client.admit(DEADLINE), &what);
        client.plant();
        std::fs::remove_file(client.state.join("bind.lock")).unwrap();
        let path = match bound {
            true => client.bound.clone(),
            false => client.state.clone(),
        };
        let aside = Rc::new(RefCell::new(None));
        let (walked, noted) = (path.clone(), Rc::clone(&aside));
        behind_the_walk_of(&path, move || {
            let aside = replaced(&walked);
            plant_in(&walked, "later");
            *noted.borrow_mut() = Some(aside);
        });
        let (status, heard, out) = client.admit(DEADLINE);
        WALKED.set(None);
        let judged = aside.borrow().clone().expect("the start walked the path");
        let named = match bound {
            true => "the mappings' directory",
            false => "the state directory",
        };
        let line = format!("{named}: {}", led_elsewhere(&path, &judged, &path));
        assert_eq!(status, 1, "{what}");
        assert_eq!(heard, [line], "{what}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(
            records(&path),
            planted("later"),
            "{what}: the path's records"
        );
        match bound {
            true => {
                let stood = names(&client.state);
                assert_eq!(stood, ["end", "ready"], "{what}: the state directory");
                assert_eq!(records(&client.state), planted("earlier"), "{what}");
                assert_eq!(
                    names(&judged),
                    ["bind.lock"],
                    "{what}: the judged directory"
                );
            }
            false => {
                let stood = names(&judged);
                assert_eq!(
                    stood,
                    ["bind.lock", "end", "ready"],
                    "{what}: the judged directory"
                );
                assert_eq!(records(&judged), planted("earlier"), "{what}");
            }
        }
        assert!(free_lock(&judged), "{what}: the judged directory's lock");
        assert!(free_lock(&client.bound), "{what}: the mappings' lock");
    }
}

#[test]
fn a_start_refuses_a_link_whose_target_changed_between_its_walk_and_its_lock() {
    let _live = Live::enter();
    for (step, one) in [("serve", false), ("start-fail", true)] {
        let what = format!("{step}, one directory: {one}");
        let client = Client::new(step, one);
        let (first, second) = linked(&client.root, &client.state);
        plant_in(&second, "later");
        client.went_on(&client.admit(DEADLINE), &what);
        client.plant();
        let (link, target) = (client.state.clone(), second.clone());
        behind_the_walk_of(&client.state, move || retargeted(&link, &target));
        let (status, heard, out) = client.admit(DEADLINE);
        WALKED.set(None);
        let line = led_elsewhere(&client.state, &first, &second);
        assert_eq!(status, 1, "{what}");
        assert_eq!(heard, [format!("the state directory: {line}")], "{what}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(
            records(&first),
            planted("earlier"),
            "{what}: the judged directory"
        );
        assert_eq!(
            records(&second),
            planted("later"),
            "{what}: the link's new target"
        );
        assert!(free_lock(&first), "{what}: the judged directory's lock");
    }
}

#[test]
fn a_start_holds_its_state_path_to_the_one_directory_its_two_paths_share() {
    let _live = Live::enter();
    for step in ["serve", "start-fail"] {
        let mut client = Client::new(step, true);
        let (link, other) = (client.root.join("link"), client.root.join("other"));
        symlink(&client.state, &link).unwrap();
        private_dir(&other);
        plant_in(&other, "later");
        let mappings = client.state.join("mappings");
        let key_file = client.root.join("principal.key");
        let changed = [
            ("--mappings", mappings.to_str().unwrap()),
            ("--key-file", key_file.to_str().unwrap()),
        ];
        client.start = start_with(step, &link, ROUTED, &changed).1;
        client.went_on(&client.admit(DEADLINE), step);
        client.plant();
        let (named, target) = (link.clone(), other.clone());
        behind_the_walk_of(&link, move || retargeted(&named, &target));
        let (status, heard, out) = client.admit(DEADLINE);
        WALKED.set(None);
        let line = led_elsewhere(&link, &client.state, &other);
        assert_eq!(status, 1, "{step}");
        assert_eq!(heard, [format!("the state directory: {line}")], "{step}");
        assert!(out.is_empty(), "{step}");
        assert_eq!(
            records(&client.state),
            planted("earlier"),
            "{step}: the one directory"
        );
        assert_eq!(
            records(&other),
            planted("later"),
            "{step}: the link's new target"
        );
        assert!(free_lock(&client.state), "{step}: the lock");
    }
}

#[test]
fn a_start_that_waits_for_its_lock_refuses_a_directory_replaced_between_two_tries() {
    let _live = Live::enter();
    for (step, one, link) in [
        ("serve", false, false),
        ("serve", true, false),
        ("start-fail", false, false),
        ("start-fail", true, false),
        ("serve", false, true),
        ("start-fail", true, true),
    ] {
        let what = format!("{step}, one directory: {one}, through a link: {link}");
        let client = Client::new(step, one);
        let targets = link.then(|| linked(&client.root, &client.state));
        let holder = OwnerLock::acquire(&client.state).unwrap();
        let ((status, heard, out), judged, named) = std::thread::scope(|scope| {
            let waiting = scope.spawn(|| client.admit(DEADLINE));
            std::thread::sleep(Duration::from_millis(150));
            assert!(!waiting.is_finished(), "{what}: the start waits");
            let (judged, named) = match &targets {
                Some((first, second)) => {
                    retargeted(&client.state, second);
                    (first.clone(), second.clone())
                }
                None => (replaced(&client.state), client.state.clone()),
            };
            plant_in(&named, "later");
            drop(holder);
            (waiting.join().expect("the waiting start"), judged, named)
        });
        let held = match one {
            true => "the mappings' directory",
            false => "the state directory",
        };
        let line = led_elsewhere(&client.state, &judged, &named);
        assert_eq!(status, 1, "{what}");
        assert_eq!(heard, [format!("{held}: {line}")], "{what}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(
            records(&judged),
            planted("earlier"),
            "{what}: the judged directory"
        );
        assert_eq!(
            records(&named),
            planted("later"),
            "{what}: the path's records"
        );
        assert!(free_lock(&judged), "{what}: the judged directory's lock");
        assert!(free_lock(&client.bound), "{what}: the mappings' lock");
    }
}

#[test]
fn a_start_reads_its_key_file_in_the_directory_its_walk_judged() {
    let root = private_scratch("key-judged");
    let keyed = |directory: &Path, digits: &str| {
        private_dir(directory);
        key_file(directory, &format!("3089={}\n", digits.repeat(32)))
    };
    let key = |path: &Path| {
        let changed = [("--key-file", path.to_str().unwrap())];
        let start = start_with("serve", &root.join("state"), ROUTED, &changed).1;
        let loaded = credential_of(&start).map(|loaded| *loaded.key.bytes());
        WALKED.set(None);
        loaded
    };

    let (keys, other) = (root.join("keys"), root.join("other"));
    let path = keyed(&keys, "6b");
    keyed(&other, "6c");
    assert_eq!(key(&path), Ok([0x6B; 32]), "the ordinary read");
    let (from, to, aside) = (other.clone(), keys.clone(), root.join("aside"));
    behind_the_walk_of(&keys, move || {
        std::fs::rename(&to, &aside).unwrap();
        std::fs::rename(&from, &to).unwrap();
    });
    assert_eq!(key(&path), Ok([0x6B; 32]), "replaced behind the walk");
    assert_eq!(key(&path), Ok([0x6C; 32]), "the path's own key");

    let (link, first, second) = (root.join("link"), root.join("first"), root.join("second"));
    keyed(&first, "6b");
    keyed(&second, "6c");
    symlink(&first, &link).unwrap();
    let path = link.join("principal.key");
    assert_eq!(
        key(&path),
        Ok([0x6B; 32]),
        "the ordinary read through a link"
    );
    let (named, target) = (link.clone(), second.clone());
    behind_the_walk_of(&link, move || retargeted(&named, &target));
    assert_eq!(key(&path), Ok([0x6B; 32]), "retargeted behind the walk");
    assert_eq!(key(&path), Ok([0x6C; 32]), "the link's own key");
    let _ = std::fs::remove_dir_all(&root);
}

fn heard_by<T>(step: impl FnOnce() -> T) -> (T, Vec<String>) {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let listener = Rc::clone(&heard);
    HEARD.set(Some(Box::new(move |line: &str| {
        listener.borrow_mut().push(line.to_owned());
    })));
    let ended = step();
    HEARD.set(None);
    WALKED.set(None);
    (ended, heard.take())
}

fn stop_of(state: &Path) -> (u8, Vec<String>) {
    let words = ["stop", "--state", state.to_str().unwrap(), "--", "true"];
    heard_by(|| run_client(words.map(OsString::from), None))
}

#[test]
fn a_stop_reads_the_records_of_the_directory_its_walk_judged() {
    crate::exact_child::run(STOPPED, DEADLINE, || {
        let root = private_scratch("stop-judged");
        let served = |directory: &Path| {
            private_dir(directory);
            let ready = "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nfirst=2048kB:10,1048576kB:0\nsecond=2048kB:6,1048576kB:0\nstart_us=1500\nus.Arena=700\nus.Burst=40\n";
            std::fs::write(directory.join("ready"), ready).unwrap();
        };
        let ended = |directory: &Path| {
            private_dir(directory);
            std::fs::write(directory.join("end"), "format=1\n").unwrap();
        };
        let unended = "the state directory holds no whole end record: none stands";
        let stood = "an end record stood ahead of the stop's words: no served start was up";
        let answer = |line: &str| (1, vec![line.to_owned()]);

        let (state, other) = (root.join("state"), root.join("other"));
        served(&state);
        ended(&other);
        assert_eq!(stop_of(&state), answer(unended), "the ordinary stop");
        assert_eq!(
            stop_of(&other),
            answer(stood),
            "the other directory's answer"
        );
        let (from, to, aside) = (other.clone(), state.clone(), root.join("aside"));
        behind_the_walk_of(&state, move || {
            std::fs::rename(&to, &aside).unwrap();
            std::fs::rename(&from, &to).unwrap();
        });
        assert_eq!(stop_of(&state), answer(unended), "replaced behind the walk");
        assert_eq!(stop_of(&state), answer(stood), "the path's own answer");

        let (link, first, second) = (root.join("link"), root.join("first"), root.join("second"));
        served(&first);
        ended(&second);
        symlink(&first, &link).unwrap();
        assert_eq!(
            stop_of(&link),
            answer(unended),
            "the ordinary stop through a link"
        );
        let (named, target) = (link.clone(), second.clone());
        behind_the_walk_of(&link, move || retargeted(&named, &target));
        assert_eq!(
            stop_of(&link),
            answer(unended),
            "retargeted behind the walk"
        );
        assert_eq!(stop_of(&link), answer(stood), "the link's own answer");
        let _ = std::fs::remove_dir_all(&root);
    });
}

fn check_of(state: &Path) -> (u8, Vec<String>, String) {
    let mut out = Vec::new();
    let (status, heard) = heard_by(|| checked(state, &mut || free(10), &mut out));
    (status, heard, String::from_utf8(out).unwrap())
}

fn result_of(code: &str) -> String {
    format!(
        "RESULT {{\"ok\": false, \"open\": null, \"reason_code\": \"{code}\", \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
    )
}

#[test]
fn a_check_refuses_a_directory_replaced_between_its_walk_and_its_lock() {
    let _live = Live::enter();
    let root = private_scratch("check-judged");
    let unrecorded = "check:record: no end record and no ready record stand";
    let ordinary = (0, vec![unrecorded.to_owned()], result_of("check:record"));
    let refused = |path: &Path, judged: &Path, named: &Path| {
        let line = led_elsewhere(path, judged, named);
        let line = format!("check:state: --state: {line}; no record was read");
        (0, vec![line], result_of("check:state"))
    };

    let state = root.join("state");
    private_dir(&state);
    assert_eq!(check_of(&state), ordinary, "the ordinary check");
    let aside = Rc::new(RefCell::new(None));
    let (walked, noted) = (state.clone(), Rc::clone(&aside));
    behind_the_walk_of(&state, move || {
        *noted.borrow_mut() = Some(replaced(&walked))
    });
    let checked = check_of(&state);
    let judged = aside.borrow().clone().expect("the check walked the path");
    assert_eq!(checked, refused(&state, &judged, &state), "replaced");
    assert_eq!(names(&judged), ["bind.lock"], "the judged directory");
    assert!(names(&state).is_empty(), "the directory at the path");
    assert!(free_lock(&judged), "the judged directory's lock");

    let link = root.join("link");
    private_dir(&link);
    let (first, second) = linked(&root, &link);
    assert_eq!(
        check_of(&link),
        ordinary,
        "the ordinary check through a link"
    );
    let (named, target) = (link.clone(), second.clone());
    behind_the_walk_of(&link, move || retargeted(&named, &target));
    assert_eq!(
        check_of(&link),
        refused(&link, &first, &second),
        "retargeted"
    );
    assert!(names(&second).is_empty(), "the link's new target");
    assert!(free_lock(&first), "the judged directory's lock");
    let _ = std::fs::remove_dir_all(&root);
}

struct Unasked;

impl Supervisor for Unasked {
    fn contain(&self) {}
}

fn linked_start(config: &Config) -> Result<Rig<Native, LinuxPlatform>, String> {
    let rig = public(config, native_stages(), LinuxPlatform, Arc::new(Unasked));
    WALKED.set(None);
    rig.map_err(|refused| match refused {
        StartError::Config(ConfigError::Mappings(cause)) => cause,
        other => panic!("refused as the configuration's mappings: {other:?}"),
    })
}

#[test]
fn a_linked_start_refuses_a_mappings_directory_replaced_between_its_walk_and_its_lock() {
    let _live = Live::enter();
    let inventory = |directory: &Path| {
        let written = mappings(false).write(&directory.join("mappings"));
        written.expect("the case writes its own inventory");
    };
    for link in [false, true] {
        let what = format!("through a link: {link}");
        let client = Client::new("serve", false);
        let config = client.start.hosted(&credential());
        let targets = link.then(|| linked(&client.root, &client.bound));
        inventory(&client.bound);
        let rig = linked_start(&config).expect("the ordinary start is admitted");
        assert!(rig.guard.is_some(), "{what}: the start holds its lock");
        assert!(!free_lock(&client.bound), "{what}: the lock is held");
        drop(rig);

        let aside = Rc::new(RefCell::new(None));
        let (walked, noted) = (client.bound.clone(), Rc::clone(&aside));
        let second = targets.as_ref().map(|(_, second)| second.clone());
        if let Some(second) = &second {
            inventory(second);
        }
        behind_the_walk_of(&client.bound, move || match second {
            Some(second) => retargeted(&walked, &second),
            None => {
                *noted.borrow_mut() = Some(replaced(&walked));
                inventory(&walked);
            }
        });
        let refused = linked_start(&config).map(drop);
        let (judged, named) = match &targets {
            Some((first, second)) => (first.clone(), second.clone()),
            None => {
                let judged = aside.borrow().clone().expect("the start walked the path");
                (judged, client.bound.clone())
            }
        };
        let line = led_elsewhere(&client.bound, &judged, &named);
        assert_eq!(
            refused,
            Err(format!("the mappings' directory: {line}")),
            "{what}"
        );
        assert!(free_lock(&judged), "{what}: the judged directory's lock");
        assert!(
            !named.join("bind.lock").exists(),
            "{what}: the path's directory"
        );
    }
}
