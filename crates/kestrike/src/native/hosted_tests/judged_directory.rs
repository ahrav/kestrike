use std::cell::RefCell;
use std::os::unix::fs::symlink;

use super::super::hosted::runtime::{Rig, public};
use super::super::hosted::{Config, ConfigError, HEARD, UNFOLLOWED, WALKED, checked};
use super::super::watchdog::Supervisor;
use super::*;

const TRIES: Duration = Duration::from_millis(50);

const STOPPED: &str = "native::hosted_tests::judged_directory::a_stop_reads_the_records_of_the_directory_its_walk_judged";

fn behind_the_walk_of(path: &Path, act: impl FnOnce() + 'static) {
    behind_walk(path, 1, act);
}

fn behind_walk(path: &Path, nth: usize, act: impl FnOnce() + 'static) {
    let (path, mut act, mut walks) = (path.to_owned(), Some(act), 0);
    WALKED.set(Some(Box::new(move |walked: &Path| {
        walks += usize::from(walked == path);
        if walks == nth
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

fn free_lock(directory: &Path) -> bool {
    OwnerLock::acquire(directory).map(drop).is_ok()
}

#[test]
fn a_start_refuses_a_directory_replaced_between_its_walk_and_its_lock() {
    let _live = Live::enter();
    for (step, one, bound, nth) in [
        ("serve", false, false, 1),
        ("serve", false, true, 1),
        ("serve", true, false, 1),
        ("serve", true, false, 2),
        ("start-fail", false, false, 1),
        ("start-fail", false, true, 1),
        ("start-fail", true, false, 1),
        ("start-fail", true, false, 2),
    ] {
        let what =
            format!("{step}, one directory: {one}, the mappings' directory: {bound}, walk {nth}");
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
        behind_walk(&path, nth, move || {
            let aside = replaced(&walked);
            plant_in(&walked, "later");
            *noted.borrow_mut() = Some(aside);
        });
        let (status, heard, out) = client.admit(DEADLINE);
        WALKED.set(None);
        let judged = aside.borrow().clone().expect("the start walked the path");
        let named = match bound || nth == 2 {
            true => "the mappings' directory",
            false => "the state directory",
        };
        let line = format!("{named}: {}", led_elsewhere(&path, &judged, &path));
        assert_eq!(status, 1, "{what}");
        assert_eq!(heard, [line], "{what}");
        assert!(out.is_empty(), "{what}");
        assert_eq!(
            kept_files(&path),
            planted("later"),
            "{what}: the path's records"
        );
        let locked = names(&path).contains(&"bind.lock".to_owned());
        assert_eq!(locked, one && nth == 1, "{what}: a lock file at the path");
        match bound {
            true => {
                let stood = names(&client.state);
                assert_eq!(stood, ["end", "ready"], "{what}: the state directory");
                assert_eq!(kept_files(&client.state), planted("earlier"), "{what}");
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
                assert_eq!(kept_files(&judged), planted("earlier"), "{what}");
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
            kept_files(&first),
            planted("earlier"),
            "{what}: the judged directory"
        );
        assert_eq!(
            kept_files(&second),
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
        client.start = Client::start_in(&client.root, step, &link, &mappings).1;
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
            kept_files(&client.state),
            planted("earlier"),
            "{step}: the one directory"
        );
        assert_eq!(
            kept_files(&other),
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
        let (walked, walks) = mpsc::channel();
        let ((status, heard, out), judged, named) = std::thread::scope(|scope| {
            let started = &client;
            let waiting = scope.spawn(move || {
                WALKED.set(Some(Box::new(move |path: &Path| {
                    let _ = walked.send(path.to_owned());
                })));
                let ended = started.admit(DEADLINE);
                WALKED.set(None);
                ended
            });
            let mut left = if one { 2 } else { 1 };
            while left > 0 {
                let path = walks.recv_timeout(DEADLINE);
                let path = path.expect("the start walks its mappings' directory");
                left -= usize::from(path == client.bound);
            }
            std::thread::sleep(TRIES);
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
            kept_files(&judged),
            planted("earlier"),
            "{what}: the judged directory"
        );
        assert_eq!(
            kept_files(&named),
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

#[test]
fn a_start_reads_no_key_file_where_its_walk_holds_no_directory() {
    let root = private_scratch("key-unheld");
    let key = |path: &Path| {
        let changed = [("--key-file", path.to_str().unwrap())];
        let start = start_with("serve", &root.join("state"), ROUTED, &changed).1;
        let loaded = credential_of(&start).map(|loaded| *loaded.key.bytes());
        WALKED.set(None);
        loaded
    };
    let unopened = Err("--key-file: File(Open)".to_owned());

    let (keys, other) = (root.join("keys"), root.join("other"));
    private_dir(&other);
    key_file(&other, &format!("3089={}\n", "6c".repeat(32)));
    let mut plain = std::fs::OpenOptions::new();
    plain.write(true).create_new(true).mode(0o600);
    plain.open(&keys).unwrap();
    let path = keys.join("principal.key");
    let spelled = |name: &str| PathBuf::from(format!("{}/{name}", keys.display()));
    assert_eq!(key(&path), unopened, "a file where the directory stands");
    let past = spelled("principal.key/");
    assert_eq!(
        key(&past),
        unopened,
        "a file there, and a name spelled past"
    );
    let (from, to, aside) = (other.clone(), keys.clone(), root.join("aside"));
    behind_the_walk_of(&keys, move || {
        std::fs::rename(&to, &aside).unwrap();
        std::fs::rename(&from, &to).unwrap();
    });
    assert_eq!(key(&path), unopened, "a directory in the file's place");

    for declined in [path.clone(), spelled("")] {
        UNFOLLOWED.set(Some(libc::ELOOP));
        assert_eq!(key(&declined), unopened, "{declined:?}: a declined lookup");
        assert_eq!(UNFOLLOWED.take(), None, "the start made its lookup");
    }
    assert_eq!(key(&path), Ok([0x6C; 32]), "the path's own key");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_key_file_path_spelled_past_its_name_names_no_regular_file() {
    let root = private_scratch("key-spelled");
    let keys = root.join("keys");
    private_dir(&keys);
    let path = key_file(&keys, &format!("3089={}\n", "6b".repeat(32)));
    let key = |path: &Path| {
        let changed = [("--key-file", path.to_str().unwrap())];
        let start = start_with("serve", &root.join("state"), ROUTED, &changed).1;
        credential_of(&start).map(|loaded| *loaded.key.bytes())
    };
    for name in ["principal.key/", "principal.key/.", "absent/", "..", ""] {
        let spelled = PathBuf::from(format!("{}/{name}", keys.display()));
        let refused = Err("--key-file: File(Kind)".to_owned());
        assert_eq!(key(&spelled), refused, "{spelled:?}");
    }
    assert_eq!(key(&path), Ok([0x6B; 32]), "the file by its name");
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
            crate::bind::fixture::record_at(directory.join("ready"), ready).unwrap();
        };
        let ended = |directory: &Path| {
            private_dir(directory);
            crate::bind::fixture::record_at(directory.join("end"), "format=1\n").unwrap();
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

        let file = root.join("file");
        crate::bind::fixture::record_at(&file, "").unwrap();
        let unheld = "--state: Not a directory (os error 20)";
        assert_eq!(stop_of(&file), answer(unheld), "a regular file");
        UNFOLLOWED.set(Some(libc::ELOOP));
        let unfollowed = "--state: Too many levels of symbolic links (os error 40)";
        assert_eq!(stop_of(&link), answer(unfollowed), "a declined lookup");
        assert_eq!(UNFOLLOWED.take(), None, "the stop made its lookup");
        let _ = std::fs::remove_dir_all(&root);
    });
}

#[test]
fn a_request_word_asks_through_the_directory_its_walk_judged() {
    let root = private_scratch("word-judged");
    let ask = |state: &Path| {
        let words = ["status", "--state", state.to_str().unwrap()];
        heard_by(|| run_client(words.map(OsString::from), None))
    };
    let unbound = |state: &Path| {
        let socket = state.join("requests");
        (
            1,
            vec![format!(
                "{socket:?}: No such file or directory (os error 2)"
            )],
        )
    };
    let unowned = |state: &Path| {
        let socket = state.join("requests");
        let refusal = "the entry is no socket of root's or of this user's alone";
        (1, vec![format!("{socket:?}: {refusal}")])
    };
    let filed = |directory: &Path| {
        private_dir(directory);
        std::fs::write(directory.join("requests"), "").unwrap();
    };

    let (state, other) = (root.join("state"), root.join("other"));
    private_dir(&state);
    filed(&other);
    assert_eq!(ask(&state), unbound(&state), "the ordinary word");
    assert_eq!(ask(&other), unowned(&other), "the other directory's answer");
    let (from, to, aside) = (other.clone(), state.clone(), root.join("aside"));
    behind_the_walk_of(&state, move || {
        std::fs::rename(&to, &aside).unwrap();
        std::fs::rename(&from, &to).unwrap();
    });
    assert_eq!(ask(&state), unbound(&state), "replaced behind the walk");
    assert_eq!(ask(&state), unowned(&state), "the path's own answer");

    let (link, first, second) = (root.join("link"), root.join("first"), root.join("second"));
    private_dir(&first);
    filed(&second);
    symlink(&first, &link).unwrap();
    assert_eq!(
        ask(&link),
        unbound(&link),
        "the ordinary word through a link"
    );
    let (named, target) = (link.clone(), second.clone());
    behind_the_walk_of(&link, move || retargeted(&named, &target));
    assert_eq!(ask(&link), unbound(&link), "retargeted behind the walk");
    assert_eq!(ask(&link), unowned(&link), "the link's own answer");
    let _ = std::fs::remove_dir_all(&root);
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

#[test]
fn a_path_that_names_a_regular_file_keeps_each_step_s_refusal() {
    let _live = Live::enter();
    let client = Client::new("serve", false);
    std::fs::remove_dir(&client.bound).unwrap();
    crate::bind::fixture::record_at(&client.bound, "").unwrap();
    let file = &client.bound;
    let unheld = "Not a directory (os error 20)";

    let (status, heard, out) = client.admit(DEADLINE);
    assert_eq!(status, 1);
    assert_eq!(heard, [format!("the mappings' directory: {unheld}")]);
    assert!(out.is_empty());
    assert_eq!(kept_files(&client.state), planted("earlier"));

    let line =
        format!("check:state: --state: taking the lock `bind.lock`: {unheld}; no record was read");
    assert_eq!(check_of(file), (0, vec![line], result_of("check:state")));

    let words = ["status", "--state", file.to_str().unwrap()];
    let asked = heard_by(|| run_client(words.map(OsString::from), None));
    assert_eq!(asked, (1, vec![format!("{file:?}: {unheld}")]));

    let config = client.start.hosted(&credential());
    let refused = linked_start(&config).map(drop);
    assert_eq!(refused, Err(format!("the lock of {file:?}: {unheld}")));
}

#[test]
fn a_path_the_kernel_declines_to_follow_keeps_each_step_s_refusal() {
    let _live = Live::enter();
    let client = Client::new("serve", false);
    let unfollowed = "Too many levels of symbolic links (os error 40)";
    let decline = || UNFOLLOWED.set(Some(libc::ELOOP));

    behind_the_walk_of(&client.state, decline);
    let (status, heard, out) = client.admit(DEADLINE);
    WALKED.set(None);
    assert_eq!(status, 1);
    assert_eq!(heard, [format!("the mappings' directory: {unfollowed}")]);
    assert!(out.is_empty());
    assert_eq!(names(&client.state), ["end", "ready"], "no lock was tried");
    assert_eq!(kept_files(&client.state), planted("earlier"));

    let state = &client.state;
    decline();
    let line = format!(
        "check:state: --state: taking the lock `bind.lock`: {unfollowed}; no record was read"
    );
    assert_eq!(check_of(state), (0, vec![line], result_of("check:state")));
    assert_eq!(names(state), ["end", "ready"], "no lock was tried");

    decline();
    let words = ["status", "--state", state.to_str().unwrap()];
    let asked = heard_by(|| run_client(words.map(OsString::from), None));
    assert_eq!(asked, (1, vec![format!("{state:?}: {unfollowed}")]));

    let config = client.start.hosted(&credential());
    decline();
    let refused = linked_start(&config).map(drop);
    let bound = &client.bound;
    assert_eq!(refused, Err(format!("the lock of {bound:?}: {unfollowed}")));
    assert!(!bound.join("bind.lock").exists(), "no lock was tried");
    assert_eq!(UNFOLLOWED.take(), None, "each step made its lookup");
}

/// Each step holds the directory its walk ended at against the directory the kernel resolves the path to.
/// The act runs at the end of each walk of the step, ahead of the kernel's lookup of the walked path: it
/// moves the directory at the step's path aside and puts a private directory under its name, so the walk
/// of that path ended at one directory and the kernel resolves the path to another. A step that asked the
/// kernel of the path and compared nothing would go on with a directory that the path does not name by
/// then. Each step is refused with `ESTALE`, takes no lock at the path, and leaves the records of the
/// directory that stood there as they were.
#[test]
fn a_path_the_kernel_resolves_elsewhere_than_the_walk_ended_keeps_each_step_s_refusal() {
    let _live = Live::enter();
    let client = Client::new("serve", false);
    let stale = "Stale file handle (os error 116)";
    let config = client.start.hosted(&credential());
    let (state, bound) = (client.state.clone(), client.bound.clone());
    let status = ["status", "--state", state.to_str().unwrap()].map(OsString::from);
    type Step<'a> = Box<dyn FnOnce() -> Vec<String> + 'a>;
    let steps: [(&Path, Step<'_>, String); 4] = [
        (
            &state,
            Box::new(|| client.admit(DEADLINE).1),
            format!("the state directory: {stale}"),
        ),
        (
            &state,
            Box::new(|| check_of(&state).1),
            format!(
                "check:state: --state: taking the lock `bind.lock`: {stale}; no record was read"
            ),
        ),
        (
            &state,
            Box::new(|| heard_by(|| run_client(status, None)).1),
            format!("{state:?}: {stale}"),
        ),
        (
            &bound,
            Box::new(|| {
                let refused = linked_start(&config).map(drop);
                vec![refused.expect_err("a start over a path that leads elsewhere")]
            }),
            format!("the lock of {bound:?}: {stale}"),
        ),
    ];
    for (path, step, line) in steps {
        let stood = kept_files(path);
        let (asides, armed) = (Asides::default(), Armed::default());
        replaced_at_each_walk_s_end(path.to_owned(), Rc::clone(&asides), Rc::clone(&armed));
        let heard = step();
        drop(armed.borrow_mut().take());
        WALKED.set(None);
        let asides = asides.borrow().clone();
        let walked = asides.first().expect("the step walked a path");
        assert_eq!(heard, std::slice::from_ref(&line), "the step's lines");
        assert_eq!(
            (names(path), kept_files(walked)),
            (Vec::<String>::new(), stood),
            "{line}: (the entries of the directory the path names, the records of the directory that \
             stood there)"
        );
        std::fs::remove_dir(path).unwrap();
        for emptied in &asides[1..] {
            std::fs::remove_dir(emptied).unwrap();
        }
        std::fs::rename(walked, path).unwrap();
    }
}

type Asides = Rc<RefCell<Vec<PathBuf>>>;
type Armed = Rc<RefCell<Option<Box<dyn std::any::Any>>>>;

/// Registers an act for the end of each walk of the rule on this thread, until `armed` is emptied. The act
/// moves the directory at `path` aside and puts a private directory under its name. A step walks other
/// paths as well, such as a key file's directory, and whichever of its walks is the one of `path`, that
/// walk ended at a directory that lost the name ahead of the kernel's lookup. `asides` lists the
/// directories moved aside, the first of them the one that stood at the start.
fn replaced_at_each_walk_s_end(path: PathBuf, asides: Asides, armed: Armed) {
    let (noted, again) = (Rc::clone(&asides), Rc::clone(&armed));
    let act = crate::bind::ahead_of("walkEnd", move || {
        let aside = path.with_extension(format!("aside-{}", noted.borrow().len()));
        std::fs::rename(&path, &aside).unwrap();
        private_dir(&path);
        noted.borrow_mut().push(aside);
        replaced_at_each_walk_s_end(path, noted, again);
    });
    *armed.borrow_mut() = Some(Box::new(act));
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

type Kind = std::io::Result<crate::bind::local_fs::Magic>;

type Reader = fn(std::os::fd::BorrowedFd<'_>) -> Kind;

fn real_unless_file(held: std::os::fd::BorrowedFd<'_>, file: Kind) -> Kind {
    let opened = std::fs::File::from(held.try_clone_to_owned()?);
    match opened.metadata()?.is_file() {
        true => file,
        false => crate::bind::local_fs::type_of(held),
    }
}

fn proc_for_a_file(held: std::os::fd::BorrowedFd<'_>) -> Kind {
    real_unless_file(held, Ok(libc::PROC_SUPER_MAGIC))
}

fn unread_for_a_file(held: std::os::fd::BorrowedFd<'_>) -> Kind {
    real_unless_file(held, Err(std::io::Error::from_raw_os_error(libc::EIO)))
}

fn served_for_a_file(held: std::os::fd::BorrowedFd<'_>) -> Kind {
    real_unless_file(held, Ok(0x6969))
}

const PROC: &str =
    "is an entry of a proc file system, which reads as another file to another process";
const UNREAD: &str = "is to stand: it could not be opened, or its file system's type, owner and mode could not be read";
const SERVED: &str = "is to stand on a local file system type: its file system's type reads 0x6969";

#[test]
fn a_start_holds_the_pin_its_mappings_are_read_from_to_the_proc_rule() {
    let _live = Live::enter();
    for (reader, rule) in [
        (proc_for_a_file as Reader, PROC),
        (unread_for_a_file, UNREAD),
        (served_for_a_file, SERVED),
    ] {
        let client = Client::new("serve", false);
        let entry = client.bound.join("mappings");
        let inventory = mappings(false);
        inventory.write(&entry).unwrap();
        let admit = || {
            super::super::hosted::admitted_on(
                &Host::system(),
                &client.start,
                TRIES,
                &mut Vec::new(),
            )
        };
        let stood = files(&client.state);
        assert!(!stood.is_empty(), "premise: an earlier start's records");
        let locks = || [&client.state, &client.bound].map(|held| held.join("bind.lock").exists());
        assert_eq!(
            locks(),
            [false; 2],
            "premise: a fresh client holds no lock file"
        );
        let judged = Rc::new(std::cell::Cell::new(false));
        let asked = Rc::clone(&judged);
        super::super::hosted::JUDGED.set(Some(Box::new(move |_: &std::fs::Metadata| {
            asked.set(true);
        })));
        crate::bind::STAND_IN_TYPE.set(Some(reader));
        let refused = admit().map(drop);
        crate::bind::STAND_IN_TYPE.set(None);
        super::super::hosted::JUDGED.set(None);
        assert_eq!(refused, Err(format!("--mappings: {entry:?} {rule}")));
        assert_eq!(
            kept_files(&client.state),
            stood,
            "{rule}: the records stand"
        );
        assert!(!judged.get(), "{rule}: the file was not opened for data");
        assert_eq!(
            locks(),
            [true; 2],
            "{rule}: the refused start left both lock files, so its refusal came behind the lock step"
        );
        assert!(free_lock(&client.bound), "{rule}: the mappings' lock");
        let (_locks, given, _) = admit().expect("the control: the pin's own type");
        assert_eq!(given, inventory, "the control decodes the pinned file");
        assert_eq!(names(&client.state), ["bind.lock"], "the control's records");
    }
}

#[test]
fn a_linked_start_holds_the_pin_its_mappings_are_read_from_to_the_proc_rule() {
    let _live = Live::enter();
    for (reader, rule) in [
        (proc_for_a_file as Reader, PROC),
        (unread_for_a_file, UNREAD),
        (served_for_a_file, SERVED),
    ] {
        let client = Client::new("serve", false);
        let config = client.start.hosted(&credential());
        let entry = client.bound.join("mappings");
        let inventory = mappings(false);
        inventory.write(&entry).unwrap();
        let lock = client.bound.join("bind.lock");
        assert!(!lock.exists(), "premise: a fresh client holds no lock file");
        crate::bind::STAND_IN_TYPE.set(Some(reader));
        let refused = linked_start(&config).map(drop);
        crate::bind::STAND_IN_TYPE.set(None);
        assert_eq!(refused, Err(format!("{entry:?} {rule}")));
        assert!(
            lock.exists(),
            "{rule}: the refused start left the lock file, so its refusal came behind the lock step"
        );
        assert!(free_lock(&client.bound), "{rule}: the mappings' lock");
        let rig = linked_start(&config).expect("the control: the pin's own type");
        assert_eq!(
            rig.mappings, inventory,
            "the control decodes the pinned file"
        );
    }
}
