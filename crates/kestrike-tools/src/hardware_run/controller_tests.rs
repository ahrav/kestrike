//! Each case starts its controller as this test executable in the role [`controller_role`], under
//! a start token of its own, and reads and writes a custody directory and a boot identity in a
//! scratch directory of its own.

use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;

use super::*;
use crate::hardware_host::held_custody;
use crate::hardware_run::lane::tests::{BOOT, Place};
use crate::restart::{Start as Token, rerun, started_again};

const KEY: &str = "KESTRIKE_CONTROLLER_START";
const ALONE: &str = "KESTRIKE_CONTROLLER_ALONE";
const LIMIT: Duration = Duration::from_secs(30);
const SCRIPT: &str = r#"export KESTRIKE_CONTROLLER_START="$1" VERB="$3" REQUEST="$4"; printf %s "$$" > "$1/controller"; exec "$2" --exact hardware_run::controller::tests::controller_role --test-threads=1 --nocapture 3>&1 >&2"#;
const HELPER: &str = r#"exec 9<>"$1/release"; read -r -t 30 _ <&9; : > "$1/gone""#;

#[test]
fn controller_role() {
    let Some(place) = started_again(KEY) else {
        return;
    };
    let mode = fs::read_to_string(place.join("mode")).unwrap();
    fs::write(place.join("verb"), std::env::var("VERB").unwrap()).unwrap();
    fs::write(place.join("request"), std::env::var("REQUEST").unwrap()).unwrap();
    let mut answer = OpenOptions::new()
        .write(true)
        .open("/proc/self/fd/3")
        .unwrap();
    answer
        .write_all(&fs::read(place.join("answer")).unwrap())
        .unwrap();
    fs::write(place.join("answered"), "").unwrap();
    match mode.as_str() {
        "answer" => {}
        "silent" => thread::sleep(LIMIT),
        "drained" => {
            drop(answer);
            for fd in [1, 2, 3] {
                // SAFETY: this process owns the three output descriptors its launcher set.
                assert_eq!(unsafe { libc::close(fd) }, 0);
            }
            fs::write(place.join("drained"), "").unwrap();
            thread::sleep(LIMIT);
        }
        "helper" => {
            let mut helper = Command::new("/bin/bash")
                .args(["-c", HELPER, "helper"])
                .arg(&place)
                .stdin(Stdio::null())
                .process_group(0)
                .spawn()
                .unwrap();
            fs::write(place.join("helper.tmp"), helper.id().to_string()).unwrap();
            fs::rename(place.join("helper.tmp"), place.join("helper")).unwrap();
            thread::sleep(LIMIT);
            helper.wait().unwrap();
        }
        _ => unreachable!(),
    }
    let code = fs::read_to_string(place.join("code")).unwrap();
    std::process::exit(code.parse().unwrap());
}

/// `mode` selects what the role does after it writes `answer` to the controller's standard
/// output, and `code` is the exit status of a role that ends by itself.
pub(crate) struct Standin {
    token: Token,
}

impl Standin {
    pub(crate) fn new(mode: &str, answer: &[u8], code: i32) -> Self {
        let token = Token::new(KEY);
        fs::write(token.place().join("mode"), mode).unwrap();
        fs::write(token.place().join("answer"), answer).unwrap();
        fs::write(token.place().join("code"), code.to_string()).unwrap();
        Self { token }
    }

    pub(crate) fn place(&self) -> &Path {
        self.token.place()
    }

    pub(crate) fn command(&self) -> Text {
        let words = [
            Text::from("/bin/sh"),
            Text::from("-c"),
            Text::from(SCRIPT),
            Text::from("controller"),
            Text::from_os(self.place().as_os_str()),
            Text::from_os(std::env::current_exe().unwrap().as_os_str()),
        ];
        shell::join(&words)
    }

    pub(crate) fn started(&self) -> bool {
        self.token.taken()
    }

    pub(crate) fn said(&self, name: &str) -> String {
        fs::read_to_string(self.place().join(name)).unwrap()
    }
}

pub(crate) fn marks(place: &Place) -> Marks {
    Marks {
        directory: place.custody.clone(),
        boot: place.boot.clone(),
        episode: Text::from("e1"),
        profile: Text::from("host-pair"),
        role: Text::from("owner"),
    }
}

fn request() -> Object {
    let mut request = Object::new();
    request.insert("case", Value::String(Text::from("the::case")));
    request
}

fn reading(table: &Path, millis: u64) -> Reading<'_> {
    Reading {
        table,
        reap: Duration::from_millis(millis),
    }
}

pub(crate) fn until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT, "the wait passed its limit");
        thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn group_of(text: &str) -> u32 {
    let (_, rest) = text.split_once("process group ").unwrap();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap()
}

fn start_time(pid: u32) -> Integer {
    let record = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let (_, fields) = record.rsplit_once(") ").unwrap();
    let start: u64 = fields.split(' ').nth(19).unwrap().parse().unwrap();
    Integer::from(start)
}

pub(crate) fn marker(place: &Place, name: &str) -> Object {
    let written = fs::read_to_string(place.custody.join(name)).unwrap();
    assert!(written.ends_with('\n'), "{written:?}");
    let Value::Object(marker) = json::parse(&written).unwrap() else {
        panic!("{written} is no object");
    };
    marker
}

fn expected_marker(custody: &str, command: &Text, processes: Object) -> Object {
    let mut marker = Object::new();
    marker.insert("boot", Value::String(Text::from(BOOT)));
    marker.insert("case", Value::String(Text::from("the::case")));
    marker.insert("custody", Value::String(Text::from(custody)));
    marker.insert("episode", Value::String(Text::from("e1")));
    marker.insert("pgid", Value::Null);
    marker.insert("processes", Value::Object(processes));
    marker.insert("profile", Value::String(Text::from("host-pair")));
    marker.insert(
        "release",
        Value::String(text!(
            "no process that `",
            command,
            " contain` started is left on the host"
        )),
    );
    marker.insert("role", Value::String(Text::from("owner")));
    // The process that wrote the marker, which is this one.
    let own = crate::json::Integer::from(u64::from(std::process::id()));
    marker.insert("supervisor", Value::Integer(own));
    marker
}

fn ended_and_closed(group: u32) -> String {
    format!(
        "within 10.0 s of the SIGKILL of its process group {group} the controller had ended with \
         status -9 and its pipes had closed: the lane read no process of it, and one that left \
         its session and released the pipes may still be at work"
    )
}

#[test]
fn a_window_with_no_answer_kills_the_group_and_marks_the_host_whatever_it_read() {
    for silent in [true, false] {
        let place = Place::new("controller-window");
        let mode = if silent { "silent" } else { "answer" };
        let standin = Standin::new(mode, b" contained the::case\n", 0);
        let asked = ask_over(
            &reading(Path::new("/proc"), 10_000),
            standin.command(),
            if silent { 0.2 } else { 30.0 },
            Text::from("contain"),
            request(),
            &marks(&place),
            None,
        );
        if !silent {
            let answered = Asked {
                code: Some(0),
                out: " contained the::case\n".to_owned(),
                left: None,
            };
            assert_eq!(asked, answered);
            assert_eq!(standin.said("verb"), "contain");
            assert_eq!(standin.said("request"), r#"{"case": "the::case"}"#);
            assert_eq!(place.markers(), Vec::<String>::new());
            continue;
        }
        let group = group_of(&asked.out);
        let left = ended_and_closed(group);
        let name = format!("controller-e1-{group}.json");
        let custody = format!("unknown: {left}; the host is left for an operator");
        let silenced = Asked {
            code: None,
            out: format!(
                "no answer within 0.2 s; {left}; the marker {name} holds the host for an operator"
            ),
            left: Some(Left {
                custody: Text::from(custody.as_str()),
                failure: None,
            }),
        };
        assert_eq!(asked, silenced);
        assert_eq!(place.markers(), [name.as_str()]);
        assert_eq!(
            marker(&place, &name),
            expected_marker(&custody, &standin.command(), Object::new())
        );
        let path = place.custody.join(&name);
        let line = format!(
            "an unknown group of host-pair/owner (episode e1): {custody}; remove {} once no \
             process that `{} contain` started is left on the host",
            path.display(),
            standin.command()
        );
        let holding = held_custody(&place.custody, Path::new("/proc"), &place.boot).unwrap();
        assert_eq!(holding, [Text::from(line)]);
        assert_eq!(held(group).unwrap(), Held::Gone);
    }
}

#[test]
fn a_marker_that_cannot_be_written_fails_the_role_and_says_to_take_the_host_offline() {
    for boot_lost in [true, false] {
        let place = Place::new("controller-unmarked");
        let mut marks = marks(&place);
        if boot_lost {
            fs::write(&place.boot, "no identity\n").unwrap();
        } else {
            fs::write(place.scratch.0.join("file"), "").unwrap();
            marks.directory = place.scratch.0.join("file").join("custody");
        }
        let refused = write_custody_marker(&marks.directory, "probe", &Object::new(), &marks.boot)
            .unwrap_err()
            .sentence();
        let standin = Standin::new("silent", b"", 0);
        let asked = ask_over(
            &reading(Path::new("/proc"), 10_000),
            standin.command(),
            0.2,
            Text::from("contain"),
            request(),
            &marks,
            None,
        );
        let left = ended_and_closed(group_of(&asked.out));
        let marked = format!(
            "its marker could not be written under {} ({refused}), so take this host offline",
            marks.directory.display()
        );
        let failure = format!(
            "the::case's controller marker could not be written under {}: {refused}",
            marks.directory.display()
        );
        let unmarked = Asked {
            code: None,
            out: format!("no answer within 0.2 s; {left}; {marked}"),
            left: Some(Left {
                custody: Text::from(format!(
                    "unknown: {left}; the host is left for an operator; {marked}"
                )),
                failure: Some(Text::from(failure)),
            }),
        };
        assert_eq!(asked, unmarked);
        assert_eq!(place.markers(), Vec::<String>::new());
    }
}

#[test]
fn a_request_behind_the_start_of_the_close_starts_no_controller() {
    for closing in [true, false] {
        let place = Place::new("controller-gate");
        let gate = Gate::default();
        *gate.closing.lock().unwrap() = closing;
        let standin = Standin::new("answer", b"relayed", 3);
        let asked = ask_over(
            &reading(Path::new("/proc"), 10_000),
            standin.command(),
            30.0,
            Text::from("contain-endpoint"),
            request(),
            &marks(&place),
            Some(&gate),
        );
        let (code, out) = if closing {
            (None, "not relayed: the lane had begun to close the case")
        } else {
            (Some(3), "relayed")
        };
        let expected = Asked {
            code,
            out: out.to_owned(),
            left: None,
        };
        assert_eq!(asked, expected);
        assert_eq!(standin.started(), !closing);
    }
}

#[test]
fn a_request_reads_the_gate_and_starts_its_controller_under_the_gate_s_lock() {
    for closes in [true, false] {
        let place = Place::new("controller-lock");
        let gate = Gate::default();
        let standin = Standin::new("answer", b"relayed", 0);
        let marks = marks(&place);
        thread::scope(|scope| {
            let mut closing = gate.closing.lock().unwrap();
            let asking = scope.spawn(|| {
                ask_over(
                    &reading(Path::new("/proc"), 10_000),
                    standin.command(),
                    30.0,
                    Text::from("contain-endpoint"),
                    request(),
                    &marks,
                    Some(&gate),
                )
            });
            thread::sleep(Duration::from_millis(300));
            assert!(
                !standin.started(),
                "the controller started under a held gate"
            );
            *closing = closes;
            drop(closing);
            let asked = asking.join().unwrap();
            assert_eq!(asked.code, (!closes).then_some(0), "{asked:?}");
            assert_eq!(standin.started(), !closes);
        });
    }
}

#[test]
fn the_gate_runs_a_start_under_its_lock_and_runs_none_once_the_close_began() {
    let gate = Gate::default();
    let locked = gate.admit(|| gate.closing.try_lock().is_err());
    assert_eq!(locked, Some(true));
    assert!(gate.closing.try_lock().is_ok());
    *gate.closing.lock().unwrap() = true;
    assert_eq!(
        gate.admit(|| panic!("a start ran behind the close")),
        None::<()>
    );
}

fn alone(name: &str) -> bool {
    if started_again(ALONE).is_some() {
        return true;
    }
    let own = Command::new(std::env::current_exe().unwrap());
    rerun(own, module_path!(), name, ALONE);
    false
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

fn spawned(standin: &Standin) -> Child {
    let words = shell::split(&standin.command()).unwrap();
    let child = Command::new(words[0].to_os().unwrap())
        .args(words[1..].iter().map(|word| word.to_os().unwrap()))
        .args(["contain", "{}"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    let begun = Instant::now();
    while !standin.place().join("answered").exists() {
        assert!(begun.elapsed() < LIMIT, "the role writes its answer");
        thread::sleep(Duration::from_millis(5));
    }
    child
}

fn killed(child: &mut Child) {
    kill_controller(child).unwrap();
    let status = process::exited_within(child, LIMIT, None).unwrap();
    assert_eq!(status.map(process::exit_code), Some(-libc::SIGKILL));
}

fn recorded(pid: u32, started: Integer) -> BTreeMap<Integer, Integer> {
    BTreeMap::from([(Integer::from(u64::from(pid)), started)])
}

#[test]
fn a_holder_outside_the_killed_group_is_named_beside_what_the_controller_had_written() {
    let name = "a_holder_outside_the_killed_group_is_named_beside_what_the_controller_had_written";
    if !alone(name) {
        return;
    }
    let place = Place::new("controller-holder");
    let standin = Standin::new("helper", b"early", 0);
    let release = standin.place().join("release");
    fifo(&release);
    let asked = ask_over(
        &reading(Path::new("/proc"), 300),
        standin.command(),
        3.0,
        Text::from("contain"),
        request(),
        &marks(&place),
        None,
    );
    let helper: u32 = standin.said("helper").parse().unwrap();
    let group = group_of(&asked.out);
    let left = format!(
        "0.3 s after the SIGKILL of its process group {group} the controller had ended with \
         status -9 and its pipes were still open, held by process {helper} of process group \
         {helper}, which may still be at work"
    );
    let name = format!("controller-e1-{group}.json");
    let custody = format!("unknown: {left}; the host is left for an operator");
    let held_open = Asked {
        code: None,
        out: format!(
            "no answer within 3.0 s; {left}; it had written 'early'; the marker {name} holds \
             the host for an operator"
        ),
        left: Some(Left {
            custody: Text::from(custody.as_str()),
            failure: None,
        }),
    };
    assert_eq!(asked, held_open);
    let mut processes = Object::new();
    processes.insert(
        Text::from(helper.to_string()),
        Value::Integer(start_time(helper)),
    );
    assert_eq!(
        marker(&place, &name),
        expected_marker(&custody, &standin.command(), processes)
    );
    let mut gate = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&release)
        .unwrap();
    gate.write_all(b"go\n").unwrap();
    until(|| standin.place().join("gone").exists());
}

#[test]
fn a_controller_that_outlives_the_wait_is_read_from_its_pipes_and_the_process_table() {
    let name = "a_controller_that_outlives_the_wait_is_read_from_its_pipes_and_the_process_table";
    if !alone(name) {
        return;
    }
    let place = Place::new("controller-remains");
    let missing = place.scratch.0.join("no-table");
    let unlisted = CustodyError::Processes(io::Error::from_raw_os_error(libc::ENOENT));
    for (mode, table) in [
        ("silent", Path::new("/proc")),
        ("silent", place.proc.as_path()),
        ("silent", missing.as_path()),
        ("drained", Path::new("/proc")),
    ] {
        let standin = Standin::new(mode, b"", 0);
        let mut child = spawned(&standin);
        let group = child.id();
        if mode == "drained" {
            until(|| standin.place().join("drained").exists());
        }
        let started = start_time(group);
        let mut pipes = Pipes::default();
        let observed = held(group);
        let read = remains(
            &mut child,
            &mut pipes,
            observed,
            |_| Ok(()),
            &reading(table, 200),
        );
        let behind = format!("0.2 s after the SIGKILL of its process group {group} the controller");
        let expected = if mode == "drained" {
            Remains {
                left: format!("{behind} had not ended and may still be at work"),
                processes: recorded(group, started),
                open: false,
            }
        } else if table == missing {
            Remains {
                left: format!(
                    "the lane could not read what its process group {group} left ({unlisted}), \
                     and the controller or a process it started may still be at work"
                ),
                processes: BTreeMap::new(),
                open: true,
            }
        } else if table == place.proc {
            Remains {
                left: format!(
                    "{behind} had not ended and its pipes were still open, held by a process \
                     the lane could not name, which may still be at work"
                ),
                processes: BTreeMap::new(),
                open: true,
            }
        } else {
            Remains {
                left: format!(
                    "{behind} had not ended and its pipes were still open, held by process \
                     {group} of process group {group}, which may still be at work"
                ),
                processes: recorded(group, started),
                open: true,
            }
        };
        assert_eq!(read, expected, "{mode} {}", table.display());
        assert!(child.stdout.is_none() && child.stderr.is_none());
        killed(&mut child);
    }
}

#[test]
fn a_failed_step_of_the_reading_is_named_and_the_host_is_still_marked() {
    let lost = io::Error::from_raw_os_error(libc::ECHILD);
    let eio = || io::Error::from_raw_os_error(libc::EIO);
    for (row, fault) in [
        format!("the controller's wait status was lost: {lost}"),
        "send failed".to_owned(),
        format!("the controller's state cannot be read: {}", eio()),
    ]
    .into_iter()
    .enumerate()
    {
        let place = Place::new("controller-faults");
        let standin = Standin::new("silent", b"", 0);
        let mut child = spawned(&standin);
        let group = child.id();
        let entry = place.proc.join(group.to_string());
        fs::create_dir(&entry).unwrap();
        let record = format!("{group} (controller) S 1 {group} {}4242", "0 ".repeat(16));
        fs::write(entry.join("stat"), record).unwrap();
        let mut pipes = Pipes::default();
        let table = reading(&place.proc, 200);
        let read = match row {
            0 => {
                let unsent = |_: &Child| panic!("a lost controller was signaled");
                remains(&mut child, &mut pipes, Ok(Held::Gone), unsent, &table)
            }
            1 => {
                let unsent = |_: &Child| Err("send failed".to_owned());
                remains(&mut child, &mut pipes, Ok(Held::Running), unsent, &table)
            }
            _ => remains(&mut child, &mut pipes, Err(eio()), |_| Ok(()), &table),
        };
        let expected = Remains {
            left: format!(
                "the lane could not read what its process group {group} left ({fault}), and \
                 the controller or a process it started may still be at work"
            ),
            processes: if row == 0 {
                BTreeMap::new()
            } else {
                recorded(group, Integer::from(4242_u64))
            },
            open: true,
        };
        assert_eq!(read, expected);
        assert_eq!(held(group).unwrap(), Held::Running);
        let unmarked = Place::new("controller-fault-marker");
        let (marked, left) = leave(
            &marks(&unmarked),
            &Value::String(Text::from("the::case")),
            group,
            &read,
            &Text::from("controller contain"),
        );
        let name = format!("controller-e1-{group}.json");
        assert_eq!(
            marked,
            format!("the marker {name} holds the host for an operator")
        );
        assert_eq!(left.failure, None);
        assert_eq!(unmarked.markers(), [name]);
        killed(&mut child);
    }
}

fn listed(table: &Path, pid: u32, state: &str, group: u32, started: &str, holds: &[&str]) {
    let entry = table.join(pid.to_string());
    fs::create_dir_all(entry.join("fd")).unwrap();
    for (descriptor, target) in holds.iter().enumerate() {
        let link = entry.join("fd").join(descriptor.to_string());
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    let record = format!(
        "{pid} (a held) pipe) {state} 1 {group} {}{started}",
        "0 ".repeat(16)
    );
    fs::write(entry.join("stat"), record).unwrap();
}

#[test]
fn the_holders_of_a_pipe_are_the_other_processes_that_hold_memory_and_a_descriptor_of_it() {
    let place = Place::new("controller-holders");
    let table = place.proc.as_path();
    let pipes = [OsString::from("pipe:[77]"), OsString::from("pipe:[78]")];
    listed(table, std::process::id(), "S", 1, "1", &["pipe:[77]"]);
    listed(table, 11, "S", 5, "4242", &["/dev/null", "pipe:[77]"]);
    listed(table, 7, "Z", 7, "99", &["pipe:[78]"]);
    for (task, state) in [(7, "Z"), (8, "R")] {
        let record = table.join("7/task").join(task.to_string());
        fs::create_dir_all(&record).unwrap();
        fs::write(record.join("stat"), format!("{task} (a) {state} 1 7")).unwrap();
    }
    listed(table, 12, "S", 12, "1", &["pipe:[79]", "socket:[77]"]);
    listed(table, 14, "Z", 14, "1", &["pipe:[77]"]);
    listed(table, 15, "S", 15, "1", &["pipe:[77]"]);
    fs::write(table.join("15/stat"), "15 (short) S 1 15 0").unwrap();
    listed(table, 16, "S", 16, "1", &["pipe:[77]"]);
    fs::remove_file(table.join("16/stat")).unwrap();
    listed(table, 17, "S", 17, "1", &["pipe:[77]"]);
    fs::remove_dir_all(table.join("17/fd")).unwrap();
    fs::create_dir(table.join("holder")).unwrap();
    let number = |n: u64| Integer::from(n);
    let holders = pipe_holders(table, &pipes).unwrap();
    assert_eq!(
        holders.into_iter().collect::<Vec<_>>(),
        [
            (number(7), (number(99), number(7))),
            (number(11), (number(4242), number(5))),
        ]
    );
    assert!(pipe_holders(table, &[]).unwrap().is_empty());
    listed(table, 18, "S", 18, "soon", &["pipe:[77]"]);
    let unread = pipe_holders(table, &pipes).unwrap_err();
    assert!(
        matches!(&unread, CustodyError::Number(field) if *field == "soon"),
        "{unread}"
    );
    let unlisted = pipe_holders(&table.join("missing"), &pipes).unwrap_err();
    assert!(
        matches!(&unlisted, CustodyError::Processes(error) if error.kind() == io::ErrorKind::NotFound),
        "{unlisted}"
    );
    // A holder whose main thread has ended and whose task list fails to read with an error that
    // is no absence may still hold memory, where the same holder with no task list, 14, holds
    // none: the read is an error that names the list.
    fs::remove_dir_all(table.join("18")).unwrap();
    listed(table, 19, "Z", 19, "1", &["pipe:[77]"]);
    fs::write(table.join("19/task"), "").unwrap();
    let undecided = pipe_holders(table, &pipes).unwrap_err();
    assert!(
        matches!(&undecided, CustodyError::Unread(path, error)
            if *path == table.join("19/task") && error.raw_os_error() == Some(libc::ENOTDIR)),
        "{undecided}"
    );
}
