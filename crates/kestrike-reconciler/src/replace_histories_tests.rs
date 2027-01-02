//! Histories of an order, each by its name, and what the preparation refuses. An expected end is worked out by hand
//! from what the history leaves on the host, and no case reads the table for it.

use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

use super::*;
use crate::attempt::{Mark, Run};
use crate::replace::Real;

/// A directory whose default access list lets another group read each new file hands that list to an attempt's
/// directory, and by it to each file that is made there, so the preparation ends ahead of its first copy. The list is
/// written out as the kernel's attribute holds it: version 2, and for the owner, the owning group, a named group, the
/// mask and the others a tag, permissions and an ID of their own.
#[test]
fn an_attempt_below_a_default_access_list_is_refused_ahead_of_its_first_copy() {
    let site = Site::new("replace-listed", false);
    let mut list = 2_u32.to_le_bytes().to_vec();
    let (none, group) = (u32::MAX, fs::metadata(site.scratch.path()).unwrap().gid());
    let entries = [
        (1, 7, none),
        (4, 5, none),
        (8, 4, group),
        (16, 7, none),
        (32, 0, none),
    ];
    for (tag, permissions, id) in entries {
        list.extend_from_slice(&u16::to_le_bytes(tag));
        list.extend_from_slice(&u16::to_le_bytes(permissions));
        list.extend_from_slice(&u32::to_le_bytes(id));
    }
    let tree = std::ffi::CString::new(site.scratch.path().as_os_str().as_bytes()).unwrap();
    let name = c"system.posix_acl_default";
    // SAFETY: both names are NUL-terminated and `list` is readable for its length, and all three outlive the call.
    let set = unsafe {
        libc::setxattr(
            tree.as_ptr(),
            name.as_ptr(),
            list.as_ptr().cast(),
            list.len(),
            0,
        )
    };
    if set != 0 {
        let error = io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::EOPNOTSUPP), "{error}");
        return crate::state::tests::not_run("the scratch file system takes no access list");
    }
    let before = site.standing();
    let end = site.begin();
    assert_eq!(end.code, 2, "{}", end.text);
    assert!(end.text.contains("default access list"), "{}", end.text);
    assert!(is_absent(&site.path("attempt/build")));
    assert_eq!(site.standing(), before);
}

/// The way back carries a change that was made since the upgrade and names the fields in which its file differs from
/// the former build's. It goes on only behind a word for each such field and for no other.
#[test]
fn a_way_back_goes_on_only_behind_the_names_of_the_fields_that_differ() {
    for (named, code) in [
        (&[][..], 2),
        (&["tick_us"], 2),
        (&["population_cap", "tick_us"], 2),
        (&["population_cap"], 0),
    ] {
        let site = Site::new("replace-differs", true);
        let mut live = config(2);
        live["population_cap"] = json!(50);
        fs::write(site.path("config.json"), live.to_string()).unwrap();
        let mut order = site.order(true);
        let begin = order.begin.as_mut().unwrap();
        begin.differs = named.iter().map(|name| (*name).to_owned()).collect();
        let end = site.call(&order).unwrap();
        assert_eq!(end.code, code, "{named:?}: {}", end.text);
        let mut expected = config(1);
        expected["population_cap"] = json!(50);
        if code == 2 {
            assert!(
                end.text.contains(r#"in the fields {"population_cap"}"#),
                "{}",
                end.text
            );
            assert!(
                !end.text.contains("secret") && !end.text.contains("50"),
                "{}",
                end.text
            );
            expected = live;
        }
        assert_eq!(site.pair().0, expected, "{named:?}");
    }
}

/// An act that fails each time it is made is made twice at the most, and a start once. A stop that fails leaves the
/// run that it was to end, and a rename that fails starts the outgoing build again. Every later act that fails ends
/// the order with what stands.
#[test]
fn an_act_that_keeps_failing_is_made_twice_at_the_most_and_a_start_once() {
    for way_back in [false, true] {
        for (act, made, code, unit) in [
            (Act::Stop, 2, 13, ("active", 1)),
            (Act::Rename, 2, 13, ("active", 2)),
            (Act::Install, 2, 14, ("inactive", 1)),
            (Act::Unit, 2, 14, ("inactive", 1)),
            (Act::Reload, 2, 14, ("inactive", 1)),
            (Act::Start, 1, 14, ("inactive", 1)),
        ] {
            let site = Site::new("replace-failing", way_back);
            site.host.borrow_mut().fails = Some(act);
            let end = site.begin();
            assert_eq!(end.code, code, "{act:?}: {}", end.text);
            let host = site.host.borrow();
            let name = format!("{act:?}").to_lowercase();
            assert_eq!(
                host.steps.iter().filter(|step| **step == name).count(),
                made,
                "{act:?}"
            );
            assert_eq!((host.unit.state, host.unit.run), unit, "{act:?}");
            let failed = format!("{name} failed: planted");
            assert_eq!(
                host.told.iter().filter(|line| **line == failed).count(),
                made,
                "{act:?}"
            );
        }
    }
}

/// A clock that does not stand two seconds above the configuration's change bars the start ahead of its line, so a
/// later call that finds the clock there makes the one start.
#[test]
fn a_clock_that_stands_below_the_rename_bars_the_start_ahead_of_its_line() {
    let site = Site::new("replace-clock", false);
    site.host.borrow_mut().settles = false;
    let end = site.begin();
    assert_eq!(end.code, 14, "{}", end.text);
    assert!(
        end.text.contains("the clock is not two seconds above"),
        "{}",
        end.text
    );
    assert_eq!(site.record().unwrap().mark, Mark::Ended(Act::Reload));
    assert_eq!(site.host.borrow().unit.run, 1);
    site.host.borrow_mut().settles = true;
    assert_eq!(site.resume().code, 0);
    site.assert_incoming_runs("behind the clock");
}

/// An install of the new executable alone left it over the former build's configuration, and its start ended. The
/// upgrade then names one digest for the build that comes in and for the one that stands: the executable reads `both`
/// throughout, and the order changes the configuration and the unit file around it. A cut at each act goes on as it
/// does over two builds.
#[test]
fn an_upgrade_over_the_new_executable_that_stands_already_changes_the_files_around_it() {
    for cut in [
        None,
        Some("stop"),
        Some("rename"),
        Some("install"),
        Some("unit"),
        Some("start"),
    ] {
        let site = Site::new("replace-repair", false);
        fs::write(site.path("build"), NEW).unwrap();
        site.host.borrow_mut().unit.state = "failed";
        let mut order = site.order(true);
        order.begin.as_mut().unwrap().outgoing = sha256_hex(NEW.as_bytes());
        let end = match cut {
            None => site.call(&order).unwrap(),
            Some(step) => {
                site.cuts(step, Cut::Behind);
                assert!(site.call(&order).is_none(), "{step}");
                site.resume()
            }
        };
        assert_eq!(end.code, 0, "{cut:?}: {}", end.text);
        assert!(end.text.contains("executable both"), "{}", end.text);
        site.assert_incoming_runs("the repair");
    }
}

/// A call that is to end behind the `verdict` hands a person the status of the build that comes in on the very file
/// that would go in, and changes nothing that a unit reads. Its attempt has no record, so no `resume` acts by it. The
/// order behind the person's word is an attempt of its own, which makes the run again.
#[test]
fn a_call_until_the_verdict_ends_behind_it_and_lets_no_resume_act() {
    for verdict in [0, 5] {
        let site = Site::new("replace-until", true);
        site.host.borrow_mut().verdict = verdict;
        let mut order = site.order(true);
        order.begin.as_mut().unwrap().tries = true;
        let before = site.standing();
        let end = site.call(&order).unwrap();
        assert_eq!(end.code, 11, "{}", end.text);
        let line =
            format!("kestrike-reconciler: verdict {verdict} on the configuration that comes in");
        assert!(end.text.starts_with(&line), "{}", end.text);
        let tried = fs::read(site.path("config.json.attempt")).unwrap();
        assert_nothing(&site, "a call with no record");
        assert_eq!(site.standing(), before);
        order.begin.as_mut().unwrap().tries = false;
        order.attempt = site.path("approved");
        assert_eq!(site.call(&order).unwrap().code, 0);
        site.assert_incoming_runs("behind the word");
        assert_eq!(
            fs::read(site.path("config.json")).unwrap(),
            tried,
            "the file that was tried"
        );
        let runs = site
            .host
            .borrow()
            .steps
            .iter()
            .filter(|step| step.starts_with("verdict"))
            .count();
        assert_eq!(runs, 2);
    }
}

/// A read that fails behind `begun restart` ends the call at 14 as it does behind `begun start`: no reply on the
/// unit, and a file at each of the three paths that cannot be read. The start that was made is made no second time.
#[test]
fn a_read_that_fails_behind_a_begun_start_of_either_build_makes_no_second_start() {
    for (step, damaged) in [("start", false), ("begun restart", true)] {
        for unread in ["reply", "build", "config.json", "unit"] {
            let site = Site::new("replace-unread-start", false);
            site.cut(if damaged { "ended stop" } else { step }, Cut::Behind);
            if damaged {
                fs::remove_file(site.path("attempt/build")).unwrap();
                let steps = site.host.borrow().steps.len();
                site.host.borrow_mut().cut = Some((steps + 2, Cut::Behind));
                assert!(
                    site.call(&site.order(false)).is_none(),
                    "the restart is cut"
                );
            }
            assert_eq!(
                site.host.borrow().unit.run,
                2,
                "premise: the start was made"
            );
            match unread {
                "reply" => site.host.borrow_mut().reply = Some(|_| Err("no reply".to_owned())),
                file => {
                    fs::set_permissions(site.path(file), fs::Permissions::from_mode(0o666)).unwrap()
                }
            }
            let end = site.resume();
            assert_eq!(end.code, 14, "{step} {unread}: {}", end.text);
            assert_eq!(site.host.borrow().unit.run, 2, "{step} {unread}");
        }
    }
}

/// The wait for the clock ends by itself: over a change two seconds old it returns at once, over one of this second it
/// returns with the clock two seconds above it, and over one that lies a day ahead it gives up behind three seconds.
#[test]
fn the_wait_for_the_clock_ends_within_three_seconds_of_sleep() {
    let now = || i64::try_from(crate::run::wall_us() / 1_000_000).unwrap();
    let mut real = Real {
        manager: String::new(),
        service: (0, 0),
    };
    let begun = Instant::now();
    assert!(real.settled(now() - 2));
    assert!(
        begun.elapsed() < Duration::from_secs(1),
        "{:?}",
        begun.elapsed()
    );
    let changed = now();
    assert!(real.settled(changed));
    assert!(now() >= changed + 2);
    let begun = Instant::now();
    assert!(!real.settled(now() + 86_400));
    let waited = begun.elapsed();
    assert!(waited >= Duration::from_secs(3), "{waited:?}");
    assert!(waited < Duration::from_secs(30), "{waited:?}");
}

/// A cut inside an install leaves the file that it was writing under the attempt's own name beside the path. The next
/// call writes that name anew from the attempt's copy, and none is left at the end.
#[test]
fn a_half_written_file_of_a_cut_install_is_written_anew() {
    for (step, name) in [("install", "build.attempt"), ("unit", "unit.attempt")] {
        let site = Site::new("replace-half", false);
        site.cut(step, Cut::Ahead);
        fs::write(site.path(name), "half").unwrap();
        assert_eq!(site.resume().code, 0, "{step}");
        site.assert_incoming_runs(step);
        assert!(is_absent(&site.path(name)), "{step}");
    }
}

/// A read of the unit that fails is an answer of its own: no reply, a reply with no `Job=` line or with two states,
/// one with an `InvocationID` of another shape, a job that waits and a state between two each bar every act, also where
/// the last reply ahead of it read a stopped unit.
#[test]
fn a_reply_that_reads_no_steady_unit_bars_every_act() {
    type Reply = fn(String) -> Result<String, String>;
    let replies: [Reply; 6] = [
        |_| Err("the manager ended with exit status: 1".to_owned()),
        |reply| Ok(reply.replace("Job=\n", "")),
        |reply| Ok(reply + "ActiveState=inactive\n"),
        |reply| Ok(reply.replace("InvocationID=0", "InvocationID=X")),
        |reply| Ok(reply.replace("Job=\n", "Job=4711\n")),
        |reply| Ok(reply.replace("ActiveState=inactive", "ActiveState=deactivating")),
    ];
    for (case, reply) in replies.into_iter().enumerate() {
        for step in [
            "begun stop",
            "stop",
            "ended stop",
            "ended rename",
            "ended reload",
        ] {
            let site = Site::new("replace-reply", false);
            site.cut(step, Cut::Behind);
            if step == "begun stop" {
                site.host.borrow_mut().unit.state = "inactive";
            }
            site.host.borrow_mut().reply = Some(reply);
            assert_nothing(&site, &format!("{case} {step}"));
            site.host.borrow_mut().reply = None;
            assert_eq!(
                site.resume().code,
                0,
                "{case} {step}: behind a reply that reads"
            );
        }
    }
}

fn is_absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o7777
}

/// The capture of a `verdict` run, and the modes of an attempt: every file that the order makes in its directory is
/// its maker's own with mode 0600, both outputs of the `verdict` among them, and the executable's copy alone is 0755.
/// The directory itself is 0710 with the service's group. The copies hold the bytes of both pairs, which a later way
/// back names, and the configuration that came in stood under a name of the attempt beside the one it replaced.
#[test]
fn an_attempt_keeps_its_record_its_captures_and_both_pairs_private_in_a_directory_of_its_own() {
    let site = Site::new("replace-modes", false);
    let (standing, _) = site.standing();
    site.cut("head", Cut::Behind);
    let candidate = site.path("config.json.attempt");
    let prepared: Value = serde_json::from_slice(&fs::read(&candidate).unwrap()).unwrap();
    assert_eq!((prepared, mode(&candidate)), (config(2), 0o644));
    assert_eq!(
        site.standing().0,
        standing,
        "the preparation changes no file of the unit"
    );
    let attempt = site.path("attempt");
    let group = fs::metadata(&attempt).unwrap().gid();
    assert_eq!(
        (mode(&attempt), group),
        (0o710, site.host.borrow().service().1)
    );
    let mut names: Vec<(String, u32)> = fs::read_dir(&attempt)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                mode(&entry.path()),
            )
        })
        .collect();
    names.sort();
    let private = |name: &str| (name.to_owned(), 0o600);
    let expected = [
        ("build".to_owned(), 0o755),
        private("former.build"),
        private("former.config"),
        private("former.unit"),
        private("record"),
        private("unit"),
        private("verdict.err"),
        private("verdict.out"),
    ];
    assert_eq!(names, expected);
    for (copy, of) in [
        ("build", "next-build"),
        ("unit", "next-unit"),
        ("former.build", "build"),
        ("former.config", "config.json"),
        ("former.unit", "unit"),
    ] {
        assert_eq!(
            fs::read(attempt.join(copy)).unwrap(),
            fs::read(site.path(of)).unwrap(),
            "{copy}"
        );
    }
    let head = site.record().unwrap().head;
    let named = |files: &[crate::attempt::Known; 3]| {
        files
            .each_ref()
            .map(|file| (file.sha256.clone(), file.mode))
    };
    let on_disk = |names: [&str; 3]| names.map(|name| sha256(&site.path(name)));
    let modes = |digests: [String; 3]| {
        let [build, config, unit] = digests;
        [(build, 0o755), (config, 0o644), (unit, 0o644)]
    };
    let incoming = on_disk(["next-build", "config.json.attempt", "next-unit"]);
    assert_eq!(named(&head.incoming), modes(incoming));
    assert_eq!(
        named(&head.outgoing),
        modes(on_disk(["build", "config.json", "unit"]))
    );
    assert_eq!(
        (head.way_back, head.verdict, head.ruled_out),
        (false, 5, None)
    );
    assert_eq!(
        (head.unit, head.invocation.as_str()),
        (Run::Up, &*format!("{:032x}", 1))
    );
    assert_eq!(site.resume().code, 0);
    assert!(
        is_absent(&candidate),
        "the one file that was checked is the one that was renamed"
    );
}

/// The entry of an install that was cut: what stands at the unit's path cannot be read as a file of this user that
/// nobody else may write. Such a read equals neither build, so nothing is put in place and nothing started.
#[test]
fn a_path_that_cannot_be_read_behind_a_cut_install_is_neither_build() {
    let plants: [fn(&Path); 4] = [
        |path| fs::remove_file(path).unwrap(),
        |path| {
            fs::rename(path, path.with_extension("moved")).unwrap();
            std::os::unix::fs::symlink(path.with_extension("moved"), path).unwrap();
        },
        |path| {
            fs::remove_file(path).unwrap();
            fs::create_dir(path).unwrap();
        },
        |path| fs::set_permissions(path, fs::Permissions::from_mode(0o775)).unwrap(),
    ];
    for (case, plant) in plants.into_iter().enumerate() {
        for file in ["build", "config.json", "unit"] {
            let site = Site::new("replace-unread", false);
            site.cut("install", Cut::Behind);
            plant(&site.path(file));
            let unit = site.host.borrow().unit.clone();
            let end = site.resume();
            assert_eq!(end.code, 14, "{case} {file}: {}", end.text);
            assert_eq!(site.host.borrow().unit, unit, "{case} {file}");
        }
    }
}

/// Today's file for the one of a past run: an install that no restart followed left a third build at the unit's
/// path, while the run goes on with the one that the running-file record names. The word that names the outgoing
/// build does not fit the path, so the order makes nothing and the third build is not written over.
#[test]
fn an_install_that_no_restart_followed_is_not_taken_for_the_build_that_runs() {
    let site = Site::new("replace-past-run", false);
    fs::write(site.path("build"), "a third build that reads format 1\n").unwrap();
    let before = site.standing();
    let end = site.begin();
    assert_eq!(end.code, 7, "{}", end.text);
    assert_eq!(site.standing(), before);
    assert!(is_absent(&site.path("attempt")));
}

/// A unit that was down already at the stop is owed no start of the outgoing build: where the order cannot go on
/// ahead of the rename it changes nothing. A unit that waited for its automatic restart is stopped and is owed none
/// either.
#[test]
fn a_unit_that_was_down_already_at_the_stop_is_not_started_on_the_outgoing_files() {
    for way_back in [false, true] {
        for state in ["inactive", "failed", "activating"] {
            let site = Site::new("replace-down", way_back);
            site.host.borrow_mut().unit.state = state;
            site.cut("ended stop", Cut::Behind);
            fs::write(site.path("attempt/build"), "damaged").unwrap();
            assert_nothing(&site, state);
            let unit = site.host.borrow().unit.clone();
            assert_eq!((unit.state, unit.run), ("inactive", 1), "{state}");
        }
    }
}

/// The outgoing bytes back behind a recorded install: another writer restored the build that the order replaced, and
/// an order that took `out` for a pending install would write over it.
#[test]
fn the_outgoing_bytes_back_behind_a_recorded_install_stay() {
    for way_back in [false, true] {
        let outgoing = if way_back { NEW } else { OLD };
        for step in ["ended install", "ended unit", "ended reload"] {
            let site = Site::new("replace-restored", way_back);
            site.cut(step, Cut::Behind);
            fs::write(site.path("build"), outgoing).unwrap();
            let text = assert_nothing(&site, step);
            assert!(text.contains("executable out"), "{text}");
        }
    }
}

/// A second preparer during the first one's stop meets the first one's lock: it makes no directory and no
/// configuration, and the first order goes on to its end.
#[test]
fn a_second_preparer_during_the_first_one_s_stop_makes_nothing() {
    let site = Site::new("replace-second", false);
    let second = |host: &mut Host| {
        let tree = host.tree.clone();
        for begins in [true, false] {
            let mut second = order(&tree, false, begins);
            second.attempt = tree.join("second");
            let end = replace(&second, host);
            assert_eq!(end.code, 6, "{}", end.text);
        }
        assert!(is_absent(&tree.join("second")) && is_absent(&tree.join("config.json.second")));
        host.told.push("second".to_owned());
    };
    site.host.borrow_mut().ahead = Some(("stop", second));
    assert_eq!(site.begin().code, 0);
    assert!(
        site.host.borrow().told.contains(&"second".to_owned()),
        "premise"
    );
    site.assert_incoming_runs("the first order");
}

/// A changed unit file: an edit behind a cut is not written over, whether the service manager has read it or not. A
/// command that the manager loaded from an edit which was taken back again bars every act as well.
#[test]
fn a_changed_unit_file_and_another_loaded_command_bar_every_act() {
    for way_back in [false, true] {
        for step in [
            "ended stop",
            "ended rename",
            "ended install",
            "ended unit",
            "ended reload",
        ] {
            let site = Site::new("replace-unit-file", way_back);
            site.cut(step, Cut::Behind);
            let edited = fs::read_to_string(site.path("unit")).unwrap() + "Nice=5\n";
            fs::write(site.path("unit"), edited).unwrap();
            let text = assert_nothing(&site, step);
            assert!(text.contains("unit file other"), "{text}");
            let site = Site::new("replace-loaded", way_back);
            site.cut(step, Cut::Behind);
            let loaded = site
                .host
                .borrow()
                .unit
                .loaded
                .replace("config.json", "other.json");
            site.host.borrow_mut().unit.loaded = loaded;
            let text = assert_nothing(&site, step);
            assert!(text.contains("holds another command"), "{text}");
        }
    }
}

/// A damaged staged copy: behind the rename an install of it changes nothing, and the path keeps the file that
/// stands. Ahead of the rename it starts the outgoing build again. A unit file of the attempt that was damaged does
/// the same, and one that is no longer needed bars nothing.
#[test]
fn a_damaged_copy_of_the_attempt_is_put_in_place_by_no_act() {
    for way_back in [false, true] {
        for (step, file, code) in [
            ("ended stop", "attempt/build", 13),
            ("ended stop", "attempt/unit", 13),
            ("ended stop", "config.json.attempt", 13),
            ("ended rename", "attempt/build", 14),
            ("ended rename", "attempt/unit", 14),
            ("ended install", "attempt/build", 0),
            ("ended install", "attempt/unit", 14),
            ("ended unit", "attempt/unit", 0),
        ] {
            let site = Site::new("replace-damaged", way_back);
            site.cut(step, Cut::Behind);
            let (files, _) = site.standing();
            let bytes = fs::read(site.path(file)).unwrap();
            fs::write(site.path(file), &bytes[1..]).unwrap();
            let end = site.resume();
            assert_eq!(end.code, code, "{step} {file}: {}", end.text);
            match code {
                0 => site.assert_incoming_runs(step),
                _ => assert_eq!(site.standing().0, files, "{step} {file}"),
            }
        }
    }
}

/// An edit to the other format between the order's one read of the configuration and its stop: what stands is no
/// longer the file that the head records, so the unit is not stopped. The same bytes give the candidate, the kept
/// copy and the head's digest, so an edit ahead of the head cannot part them.
#[test]
fn an_edit_to_the_other_format_between_the_read_and_the_stop_stops_nothing() {
    for at in ["head", "begun stop"] {
        let site = Site::new("replace-edited", false);
        site.host.borrow_mut().ahead = Some((at, |host| {
            fs::write(host.path("config.json"), config(2).to_string()).unwrap();
        }));
        let end = site.begin();
        let host = site.host.borrow();
        match at {
            "head" => {
                assert_eq!(end.code, 14, "{}", end.text);
                assert!(
                    end.text.contains("configuration other of format 2"),
                    "{}",
                    end.text
                );
                assert_eq!((host.unit.state, host.unit.run), ("active", 1));
            }
            // The edit comes behind the read that the stop stands on. The next read sees it, ahead of the rename.
            _ => {
                assert_eq!(end.code, 14, "{}", end.text);
                assert_eq!((host.unit.state, host.unit.run), ("inactive", 1));
            }
        }
        drop(host);
        assert_eq!(site.pair().0, config(2), "the edit stays");
        assert_eq!(site.pair().1, OLD);
    }
}

/// A boot in the middle of the order starts the enabled unit on what stands. Ahead of the rename the outgoing pair
/// runs again, and the call ends over it at 13. Behind the rename and behind the install the run is none of the
/// order's, so nothing is changed, and the line says what stands.
#[test]
fn a_boot_in_the_middle_of_the_order_ends_it_over_what_the_boot_started() {
    for way_back in [false, true] {
        for (step, code, stands) in [
            ("ended stop", 13, "configuration out of format"),
            (
                "ended rename",
                14,
                "executable out, unit file out, unit down, another run",
            ),
            (
                "ended install",
                14,
                "executable in, unit file out, unit up, another run",
            ),
            (
                "ended reload",
                14,
                "executable in, unit file in, unit up, another run",
            ),
        ] {
            let site = Site::new("replace-boot", way_back);
            site.cut(step, Cut::Behind);
            let boot = |host: &mut Host| {
                host.unit.loaded = fs::read_to_string(host.path("unit")).unwrap();
                host.start();
            };
            boot(&mut site.host.borrow_mut());
            let before = site.standing();
            let end = site.resume();
            assert_eq!(end.code, code, "{step}: {}", end.text);
            assert!(end.text.contains(stands), "{step}: {}", end.text);
            assert_eq!(site.standing(), before, "{step}");
        }
    }
}

/// A build that comes out and was ruled out is started by no call, also where the order cannot go on ahead of the
/// rename, and the order still goes forward over it. The ruling of the head binds every later call.
#[test]
fn a_ruled_out_outgoing_build_is_started_by_no_call() {
    for way_back in [false, true] {
        let outgoing = if way_back { NEW } else { OLD };
        for damaged in [false, true] {
            let site = Site::new("replace-ruled-out", way_back);
            site.cuts("ended stop", Cut::Behind);
            let order = Order {
                begin: site.order(true).begin,
                ..site.rules_out(outgoing)
            };
            assert!(site.call(&order).is_none());
            if !damaged {
                assert_eq!(site.resume().code, 0);
                continue;
            }
            fs::write(site.path("attempt/build"), "damaged").unwrap();
            assert_nothing(&site, "ruled out at the head");
        }
        let site = Site::new("replace-ruled-out-since", way_back);
        site.cut("ended stop", Cut::Behind);
        fs::write(site.path("attempt/build"), "damaged").unwrap();
        assert_eq!(site.call(&site.rules_out(outgoing)).unwrap().code, 14);
        assert_nothing(&site, "ruled out since");
        let end = site.call(&site.rules_out("a third build\n")).unwrap();
        assert_eq!(end.code, 2, "a ruling on neither build: {}", end.text);
    }
}

/// The holds are a person's to judge. Without the word, with the digest of another text and behind a hold that was
/// written since, a call prints the file and its digest and makes nothing. A file that is cut short, one with another
/// first line and an absent one stand as a hold, whatever the word says.
#[test]
fn an_order_goes_on_only_behind_the_word_on_the_holds_that_stand_now() {
    let held = format!("{HOLDS}hold to:host-7:login-1 2026-12-30T00:00:00Z enabled active\n");
    for begins in [true, false] {
        for (text, no_hold, code) in [
            (HOLDS, None, 11),
            (HOLDS, Some(sha256_hex(held.as_bytes())), 11),
            (&*held, Some(sha256_hex(HOLDS.as_bytes())), 11),
            (
                held.trim_end(),
                Some(sha256_hex(held.trim_end().as_bytes())),
                2,
            ),
            (
                "holds another v1\n",
                Some(sha256_hex(b"holds another v1\n")),
                2,
            ),
        ] {
            let site = Site::new("replace-holds", false);
            if !begins {
                site.cut("ended stop", Cut::Behind);
            }
            fs::write(site.path("holds"), text).unwrap();
            let (before, steps) = (site.standing(), site.host.borrow().steps.len());
            let end = site
                .call(&Order {
                    no_hold,
                    ..site.order(begins)
                })
                .unwrap();
            assert_eq!(end.code, code, "{text:?}: {}", end.text);
            assert_eq!(
                (site.standing(), site.host.borrow().steps.len()),
                (before, steps)
            );
            assert_eq!(is_absent(&site.path("attempt")), begins);
            if code == 11 {
                let word = format!("--no-hold-stands {}`", sha256_hex(text.as_bytes()));
                assert!(
                    end.text.starts_with(text) && end.text.contains(&word),
                    "{}",
                    end.text
                );
            }
        }
    }
    let site = Site::new("replace-no-holds", false);
    fs::remove_file(site.path("holds")).unwrap();
    assert_eq!(site.begin().code, 2);
    assert!(is_absent(&site.path("holds")), "the open makes no file");
}

/// The unit file that comes in, with `from` changed to `to`.
fn edited(site: &Site, from: &str, to: &str) {
    let text = fs::read_to_string(site.path("next-unit")).unwrap();
    assert!(text.contains(from), "premise");
    fs::write(site.path("next-unit"), text.replace(from, to)).unwrap();
}

/// The preparation ends at its first refusal with every file that a unit reads as it was and the unit as it ran: a
/// `verdict` of 2, a unit file with another command, with a second one or with no `LimitCORE=1`, a unit between two
/// states, one that runs and is not enabled, a manager that names another command, an attempt's directory that stands already, one of another name and
/// one below a directory that others can write.
#[test]
fn a_refusal_in_the_preparation_changes_no_file_that_a_unit_reads() {
    type Plant = fn(&Site, &mut Order);
    let plants: [(&str, Plant); 10] = [
        ("verdict 2", |site, _| site.host.borrow_mut().verdict = 2),
        ("no one line `ExecStart=", |site, _| {
            edited(site, " run ", " verdict ")
        }),
        ("no one line `ExecStart=", |site, _| {
            edited(site, "Restart=always\n", "ExecStart=/bin/true\n")
        }),
        ("no one line `LimitCORE=1`", |site, _| {
            edited(site, "LimitCORE=1\n", "")
        }),
        ("the unit reads between", |site, _| {
            site.host.borrow_mut().unit.job = "77"
        }),
        ("the unit runs and is not enabled", |site, _| {
            let disabled = |reply: String| Ok(reply.replace("=enabled", "=disabled"));
            site.host.borrow_mut().reply = Some(disabled);
        }),
        ("names no one command", |site, _| {
            site.host.borrow_mut().unit.loaded = "ExecStart=/bin/sh -c run\n".to_owned();
        }),
        ("File exists", |site, _| {
            fs::create_dir(site.path("attempt")).unwrap()
        }),
        ("its name is not 1 to 64", |site, order| {
            order.attempt = site.path("a.b")
        }),
        ("another user can write", |site, order| {
            fs::create_dir(site.path("open")).unwrap();
            let open = fs::Permissions::from_mode(0o777);
            fs::set_permissions(site.path("open"), open).unwrap();
            order.attempt = site.path("open/attempt");
        }),
    ];
    for (cause, plant) in plants {
        let site = Site::new("replace-refused", false);
        let mut order = site.order(true);
        plant(&site, &mut order);
        let before = site.standing();
        let end = site.call(&order).unwrap();
        assert_eq!(end.code, 2, "{cause}: {}", end.text);
        assert!(end.text.contains(cause), "{cause}: {}", end.text);
        assert_eq!(site.standing(), before, "{cause}");
    }
    let site = Site::new("replace-disabled", false);
    site.host.borrow_mut().unit.state = "inactive";
    site.host.borrow_mut().reply = Some(|reply| Ok(reply.replace("=enabled", "=disabled")));
    let end = site.begin();
    assert_eq!(
        end.code, 0,
        "a unit that is down keeps no run to forget: {}",
        end.text
    );
}
