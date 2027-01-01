//! The fake `campaign`, `aws`, `git` and `cargo` of the host cases. Each
//! reads its case's control files, logs each call as a JSON line, and
//! keeps the bucket as a directory tree. A case puts `aws`, `git` and
//! `cargo` on `PATH`; a build's `campaign` is [`launcher`]'s program where
//! a case names no other, which starts the fake `campaign` at the case's
//! [`CAMPAIGN`].

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const CASE: &str = "SIM_HOST_FAKE";
pub const NAMES: [&str; 4] = ["campaign", "aws", "git", "cargo"];

/// Where, under a case's directory, the link stands that [`launcher`]'s
/// program starts: this executable under the fake `campaign`'s name. It
/// stands outside the case's `bin`, the directory a case puts on `PATH`,
/// so a case adds no `campaign` to `PATH`.
pub const CAMPAIGN: &str = "fake/campaign";

/// Names, to the fake that [`launcher`]'s program started, the path that
/// program was started under: the `campaign` of one build's tree. A fake
/// `campaign` that no launcher started reads the variable as its start's
/// environment holds it; a host that a case builds starts without it,
/// so such a fake logs no program there.
pub const LAUNCHED: &str = "SIM_HOST_LAUNCHED";

/// Names, to the fake that a program of [`marked_launcher`] started, the
/// mark that program set ahead of its `exec`. A host that a case builds
/// starts without it.
pub const MARK: &str = "SIM_HOST_MARK";

/// The bytes of the program a case stores, installs and builds as
/// `campaign` where it names no other: a script that replaces its shell
/// by the link [`CAMPAIGN`] of the case [`CASE`] names, with the words it
/// was given and its own path in [`LAUNCHED`]. The fake so runs in the
/// process the host started, and a store, fetch, digest and install of
/// such a `campaign` carries these few bytes where this executable's
/// would write megabytes to the volume for each build of each case. Two
/// programs are longer on purpose: [`marked_launcher`]'s with a case's
/// comment behind it, and this executable itself where the fake `cargo`
/// finds the control `cargo.native`. The variables of the start reach
/// the fake through the shell, which sets [`LAUNCHED`] and may set its
/// own, as `PWD`.
pub fn launcher() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BYTES
        .get_or_init(|| {
            format!(
                "#!/bin/sh\n{LAUNCHED}=$0\nexport {LAUNCHED}\nexec \"${CASE}/{CAMPAIGN}\" \"$@\"\n"
            )
        })
        .as_bytes()
}

/// [`launcher`]'s program with two lines more ahead of its `exec`, which
/// set [`MARK`] to `mark`, a word of letters and hyphens, and export it.
/// The fake logs the mark with each start, so a case reads from a start's
/// line which bytes of a build's `campaign` the host ran: the shell runs
/// those lines only where it reads this program.
pub fn marked_launcher(mark: &str) -> Vec<u8> {
    let plain = std::str::from_utf8(launcher()).expect("the launcher is text");
    let marked = plain.replacen("exec ", &format!("{MARK}={mark}\nexport {MARK}\nexec "), 1);
    assert_ne!(marked, plain, "the launcher holds an `exec` line");
    marked.into_bytes()
}

/// The shell that writes [`launcher`]'s program at `program`, with the
/// program's text as its input. It starts without the harness's
/// `SHELLOPTS`: a Bash that reads `noexec` from an exported one runs
/// neither the redirection nor `chmod`.
pub fn writer(program: &Path) -> std::process::Command {
    let mut shell = std::process::Command::new("sh");
    shell
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(program)
        .env_remove("SHELLOPTS")
        .stdin(std::process::Stdio::piped());
    shell
}

/// Writes [`launcher`]'s program at `program` as a file its owner can
/// start, as a build leaves its `campaign`. The shell of [`writer`] opens
/// the file for writing, so no thread of this process holds a writable
/// descriptor of it: a child that another thread forked would inherit one
/// and keep it until its `exec`, and a start of `program` in that span
/// would fail with `ETXTBSY`.
pub fn write_launcher(program: &Path) {
    let mut shell = writer(program).spawn().expect("a shell starts");
    let written = shell
        .stdin
        .take()
        .expect("the shell's input")
        .write_all(launcher());
    let ended = shell.wait().expect("the shell ends");
    assert!(
        written.is_ok() && ended.success(),
        "the launcher at {}",
        program.display()
    );
}

pub const BACKLOG: &str = "backlog holds 64 failure pins without a resolved disposition at limit 64; dispose findings or raise backlog";

static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn terminated(_: libc::c_int) {
    TERMINATED.store(true, Ordering::SeqCst);
}

/// Milliseconds since the Unix epoch, the clock of a record's `written`.
fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after the epoch")
        .as_millis() as u64
}

fn clock_ms(clock: libc::clockid_t) -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid `timespec` for the call to fill.
    let read = unsafe { libc::clock_gettime(clock, &mut now) };
    assert_eq!(read, 0, "the clock reads");
    u64::try_from(now.tv_sec).unwrap_or(0) * 1000
        + u64::try_from(now.tv_nsec).unwrap_or(0) / 1_000_000
}

pub fn now_ms() -> u64 {
    clock_ms(libc::CLOCK_MONOTONIC)
}

pub fn boot_ms() -> u64 {
    clock_ms(libc::CLOCK_BOOTTIME)
}

fn log(case: &Path, entry: &Value) {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(case.join("log"))
        .expect("the fake's log opens");
    file.write_all(format!("{entry}\n").as_bytes())
        .expect("the fake's log is written");
}

fn word(case: &Path, name: &str, index: usize) -> Option<String> {
    fs::read_to_string(case.join(name))
        .ok()
        .and_then(|text| text.split_whitespace().nth(index).map(str::to_owned))
}

fn scripted(case: &Path, name: &str, index: usize, default: u64) -> u64 {
    word(case, name, index)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn ordinal(case: &Path, command: &str) -> usize {
    let path = case.join(format!("{command}.count"));
    let count: usize = fs::read_to_string(&path)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0);
    fs::write(&path, (count + 1).to_string()).expect("the count is written");
    count
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn complete_lines(path: &Path) -> u64 {
    fs::read(path).map_or(0, |bytes| {
        bytes.iter().filter(|byte| **byte == b'\n').count() as u64
    })
}

/// The build record envelope `campaign sim archive` writes for a checkout
/// at `head`, with the provenance in the case's `archive.provenance` when
/// that file is present and a clean checkout of `head` otherwise.
pub fn build_record(case: &Path, head: &str) -> String {
    let provenance = fs::read_to_string(case.join("archive.provenance"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({"revision": head, "dirty": false, "untracked": 0}));
    json!({"format": 1, "kind": "build", "record": {"provenance": provenance},
           "sha256": "0".repeat(64)})
    .to_string()
}

pub fn head(case: &Path) -> String {
    fs::read_to_string(case.join("git.head"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn checked_out(case: &Path) -> String {
    fs::read_to_string(case.join("checkout.head"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn fake(name: &str) -> ExitCode {
    let case = PathBuf::from(std::env::var_os(CASE).expect("the fake runs inside a case"));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match name {
        "campaign" => campaign(&case, &args),
        "aws" => aws(&case, &args),
        "git" => git(&case, &args),
        _ => cargo(&case, &args),
    };
    ExitCode::from(u8::try_from(code).unwrap_or(255))
}

fn campaign(case: &Path, args: &[String]) -> u64 {
    let handler = terminated as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: `terminated` only stores to an atomic.
    let installed = unsafe { libc::signal(libc::SIGTERM, handler) };
    assert_ne!(
        installed,
        libc::SIG_ERR,
        "the fake's SIGTERM handler installs"
    );
    let command = args.first().cloned().unwrap_or_default();
    match (command.as_str(), args.get(1).map(String::as_str)) {
        ("sweep-status" | "findings", _) => return report(case, &command, args),
        ("sim", Some("archive")) => return archive(case, args),
        ("sim", Some("capabilities")) => return capabilities(case, args),
        _ => {}
    }
    let index = ordinal(case, &command);
    let code = scripted(case, &format!("{command}.codes"), index, 0);
    log(
        case,
        &json!({"event": "start", "command": command, "index": index, "t": now_ms(),
                "boot_ms": boot_ms(),
                "args": args, "program": std::env::var(LAUNCHED).ok(),
                "mark": std::env::var(MARK).ok(),
                "pid": std::process::id(), "parent": std::os::unix::process::parent_id()}),
    );
    let root = flag(args, "--root").map(PathBuf::from);
    let code = match (command.as_str(), root) {
        ("sweep", Some(root)) => sweep(case, args, &root, index, code),
        ("confirm", Some(root)) => confirm(case, &root, index, code),
        ("dispose", None) => dispose(args, code),
        _ => 2,
    };
    let terminated = TERMINATED.load(Ordering::SeqCst);
    if terminated {
        log(
            case,
            &json!({"event": "signal", "command": command, "index": index, "t": now_ms()}),
        );
        let linger = scripted(case, &format!("{command}.linger"), index, 0);
        std::thread::sleep(Duration::from_millis(linger));
    }
    log(
        case,
        &json!({"event": "exit", "command": command, "index": index, "t": now_ms(),
                "boot_ms": boot_ms(),
                "code": code, "terminated": terminated}),
    );
    code
}

fn report(case: &Path, command: &str, args: &[String]) -> u64 {
    if command == "sweep-status" {
        if case.join("sweep-status.fail").exists() {
            eprintln!("campaign sweep-status: a scripted failure");
            return 4;
        }
        let root = PathBuf::from(flag(args, "--root").unwrap_or_default());
        // The runner asks for a root's status behind each sweep's exit,
        // once it has saved what the exit means for the root, and waits
        // for the answer before it pauses or goes on. While the control
        // `sweep-status.state` stands, the call logs a `state` event with
        // what the runner's state file records of that root then: its
        // stints, its failures and the deadline of its retry on the boot
        // clock, with that clock's reading. The file is read within the
        // bound the host holds it to; one that is longer, or that does not
        // parse, logs no record.
        if case.join("sweep-status.state").exists() {
            let campaign = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let record = root
                .parent()
                .and_then(Path::parent)
                .and_then(|state| {
                    sim_host::file::read_plain(
                        &sim_host::state::path(state),
                        sim_host::state::BOUND,
                    )
                    .ok()
                    .flatten()
                })
                .and_then(|state| serde_json::from_slice::<Value>(&state).ok())
                .map(|state| {
                    let root = &state["roots"][campaign.as_str()];
                    json!({"stints": root["stints"], "failures": root["failures"],
                           "retry_until_ms": root["retry"]["until_ms"]})
                });
            log(
                case,
                &json!({"event": "state", "command": command, "root": campaign,
                        "t": now_ms(), "boot_ms": boot_ms(), "record": record}),
            );
        }
        let runs: u64 = fs::read_to_string(root.join("runs"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0);
        let campaign = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        println!(
            "{}",
            json!({"campaign": campaign, "runs": runs, "pass": runs,
                   "suspects": complete_lines(&root.join("suspects.jsonl"))})
        );
        return 0;
    }
    let state = PathBuf::from(flag(args, "--state").unwrap_or_default());
    if !state.is_dir() || case.join("findings.fail").exists() {
        eprintln!("campaign findings: no state directory");
        return 2;
    }
    // `findings.stop` lets a case send a stop to the caller while the
    // listing stands, so that the caller meets it behind the listing's
    // exit. The command writes the file `findings.held` and waits for the
    // case's `findings.release`, two minutes at the most: the case stops
    // its own child there and sends it the signal, which stays pending.
    // Behind its listing the command leaves a shell that signals nothing,
    // is handed no process id and holds none of this command's output.
    // The shell notes its parent while this command waits for it, and
    // then waits until its parent is another process, which it is from
    // the moment this command has exited and can be waited for; it then
    // writes the file `findings.exited`, at which the case lets its
    // child go on.
    let stop = case.join("findings.stop").exists();
    if stop {
        fs::write(case.join("findings.held"), "").expect("the held marker is written");
        let release = case.join("findings.release");
        wait_until(
            Instant::now() + Duration::from_secs(120),
            Duration::from_millis(10),
            || release.exists(),
        );
    }
    match fs::read_to_string(case.join("findings.json")) {
        Ok(text) => print!("{}", disposed(&state, text)),
        Err(_) => print!(r#"{{"findings":[],"release_blockers":[]}}"#),
    }
    if stop {
        let watching = case.join("findings.watching");
        let shell = std::process::Command::new("sh")
            .args([
                "-c",
                "p=$PPID; : >\"$1\"; n=0; \
                 while [ \"$(cut -d' ' -f4 \"/proc/$$/stat\")\" = \"$p\" ] && [ \"$n\" -lt 6000 ]; \
                 do sleep 0.01; n=$((n + 1)); done; : >\"$0\"",
            ])
            .arg(case.join("findings.exited"))
            .arg(&watching)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the shell starts");
        wait_until(
            Instant::now() + Duration::from_secs(60),
            Duration::from_millis(5),
            || watching.exists(),
        );
        // The shell outlives this command, which therefore does not wait
        // for it.
        std::mem::forget(shell);
    }
    0
}

fn disposition(state: &Path, finding: &str) -> PathBuf {
    state.join(format!("{finding}.disposition"))
}

/// `disposed` sets `"resolved": true` on each finding whose
/// `<id>.disposition` file exists under `state`. When zero findings match,
/// `disposed` returns `text` unchanged.
fn disposed(state: &Path, text: String) -> String {
    let Ok(mut listing) = serde_json::from_str::<Value>(&text) else {
        return text;
    };
    let mut changed = false;
    for row in listing["findings"].as_array_mut().into_iter().flatten() {
        let evidence = row["id"]
            .as_str()
            .and_then(|id| fs::read_to_string(disposition(state, id)).ok());
        if let Some(evidence) = evidence {
            row["resolved"] = json!(true);
            if let Some(entries) = row["dispositions"].as_array_mut() {
                let number = entries.len() + 1;
                entries.push(json!({"number": number, "decision": "resolved",
                                    "evidence": evidence}));
            }
            changed = true;
        }
    }
    if changed { listing.to_string() } else { text }
}

fn dispose(args: &[String], code: u64) -> u64 {
    if code != 0 {
        eprintln!("campaign dispose: a scripted failure with code {code}");
        return code;
    }
    let finding = flag(args, "--finding").unwrap_or_default();
    let state = PathBuf::from(flag(args, "--state").unwrap_or_default());
    let evidence = flag(args, "--evidence").unwrap_or_default();
    fs::write(disposition(&state, &finding), &evidence).expect("the disposition is written");
    println!(
        "{}",
        json!({"disposition": {"finding": finding, "evidence": evidence,
                               "decision": flag(args, "--disposition")}})
    );
    0
}

fn archive(case: &Path, args: &[String]) -> u64 {
    let Some(output) = flag(args, "--output") else {
        return 2;
    };
    let output = PathBuf::from(output);
    let head = checked_out(case);
    let code = scripted(case, "archive.codes", ordinal(case, "archive"), 0);
    if code != 0 {
        log(
            case,
            &json!({"event": "archive-failed", "command": "campaign", "t": now_ms(), "code": code}),
        );
        eprintln!("campaign sim archive: a scripted failure with code {code}");
        return code;
    }
    log(
        case,
        &json!({"event": "archive", "command": "campaign", "t": now_ms(), "head": head,
                "opt_level": std::env::var("CARGO_PROFILE_DEV_OPT_LEVEL").ok()}),
    );
    fs::create_dir_all(&output).expect("the archive directory");
    fs::set_permissions(&output, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .expect("the archive directory's mode");
    fs::write(output.join("build"), build_record(case, &head)).expect("the build record");
    fs::write(output.join("worker"), "worker").expect("the worker");
    0
}

fn capabilities(case: &Path, args: &[String]) -> u64 {
    let archive = PathBuf::from(flag(args, "--archive").unwrap_or_default());
    let profile = flag(args, "--profile");
    log(
        case,
        &json!({"event": "capabilities", "command": "campaign", "t": now_ms(),
                "archive": archive, "profile": profile}),
    );
    if fs::read(archive.join("worker")).ok().as_deref() != Some(b"worker".as_slice()) {
        eprintln!("campaign sim capabilities: the archive's worker differs from its record");
        return 2;
    }
    if let Some(names) = &profile {
        if case.join("capabilities.usage").exists() {
            eprintln!("usage: campaign sim archive --output DIR [--cargo PATH]");
            return 2;
        }
        let ended = |class: &str, reason: String| {
            println!(
                "{}",
                json!({"artifact": flag(args, "--artifacts"), "capabilities": null,
                       "class": class, "reason": reason})
            );
        };
        let code = scripted(case, "capabilities.codes", ordinal(case, "capabilities"), 0);
        if code != 0 {
            ended("incomplete", format!("a scripted failure with code {code}"));
            return code;
        }
        let refused = fs::read_to_string(case.join("capabilities.refused")).unwrap_or_default();
        let refused = names
            .split(',')
            .find(|name| refused.split_whitespace().any(|listed| listed == *name));
        if let Some(name) = refused {
            ended(
                "rejected",
                format!("profile {name} has no listed held bounds"),
            );
            return 2;
        }
    }
    println!("{{\"capabilities\":\"profile: a\"}}");
    0
}

fn wait_until(until: Instant, step: Duration, done: impl Fn() -> bool) {
    while Instant::now() < until && !TERMINATED.load(Ordering::SeqCst) && !done() {
        std::thread::sleep(step);
    }
}

fn wait(until: Instant) {
    wait_until(until, Duration::from_millis(20), || false);
}

fn append(root: &Path, text: &str) {
    if text.is_empty() {
        return;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("suspects.jsonl"))
        .expect("the suspect list opens")
        .write_all(text.as_bytes())
        .expect("a suspect line is written");
}

fn lines(campaign: &str, index: usize, count: u64) -> String {
    (0..count)
        .map(|run| {
            format!(
                "{}\n",
                json!({"campaign": campaign, "run": run, "sweep": index})
            )
        })
        .collect()
}

fn sweep(case: &Path, args: &[String], root: &Path, index: usize, code: u64) -> u64 {
    if (2..=4).contains(&code) {
        eprintln!("campaign sweep: a scripted failure with code {code}");
        return code;
    }
    let campaign = flag(args, "--campaign").unwrap_or_default();
    sim_host::file::private_dir(root).expect("the root is created");
    let bound = root.join("sweep.json");
    let binding = format!(
        "{campaign} {}",
        args.iter()
            .enumerate()
            .filter(|(position, _)| *position > 0 && args[position - 1] == "--set")
            .map(|(_, value)| value.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    match fs::read_to_string(&bound) {
        Ok(text) if text != binding => {
            eprintln!("campaign sweep: the root holds {text}");
            return 2;
        }
        Ok(_) => {}
        Err(_) => fs::write(&bound, &binding).expect("sweep.json is written"),
    }
    let runs: u64 = fs::read_to_string(root.join("runs"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0);
    fs::write(root.join("runs"), (runs + 10).to_string()).expect("the runs are written");
    append(
        root,
        &lines(&campaign, index, scripted(case, "sweep.suspects", index, 0)),
    );
    if scripted(case, "sweep.torn", index, 0) == 1 {
        append(root, "{\"torn\":");
    }
    let cpu = scripted(case, "sweep.cpu", index, 0);
    if let Some(cgroup) = flag(args, "--cgroup-root") {
        let group = Path::new(&cgroup).join("sweep");
        fs::create_dir_all(&group).expect("the sweep group is created");
        let stat = group.join("cpu.stat");
        let used: u64 = fs::read_to_string(&stat)
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("usage_usec "))
                    .and_then(|value| value.trim().parse().ok())
            })
            .unwrap_or(0);
        let text = if scripted(case, "sweep.cpu_broken", index, 0) == 1 {
            "user_usec 0\n".to_owned()
        } else {
            format!("usage_usec {}\nuser_usec 0\n", used + cpu)
        };
        fs::write(&stat, text).expect("cpu.stat is written");
    }
    let length = flag(args, "--for")
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    if scripted(case, "sweep.after_confirm", index, 0) == 1 {
        wait_until(
            Instant::now() + Duration::from_secs(60),
            Duration::from_millis(1),
            || {
                fs::read_to_string(case.join("log"))
                    .unwrap_or_default()
                    .contains("\"command\":\"confirm\",\"event\":\"exit\"")
            },
        );
    } else if scripted(case, "sweep.releases", index, 0) == 1 {
        // The sweep runs until the case writes the release file of its
        // index or a signal ends it, whatever its stint, and two minutes
        // at most: a case ends such a sweep when it chooses, by a file of
        // its own and no signal to a process, or leaves it to the stop of
        // its runner.
        let release = case.join(format!("sweep.release.{index}"));
        wait_until(
            Instant::now() + Duration::from_secs(120),
            Duration::from_millis(10),
            || release.exists(),
        );
    } else {
        wait(Instant::now() + Duration::from_secs(length));
    }
    std::thread::sleep(Duration::from_millis(scripted(
        case,
        "sweep.late_delay",
        index,
        0,
    )));
    append(
        root,
        &lines(&campaign, index, scripted(case, "sweep.late", index, 0)),
    );
    code
}

fn findings(case: &Path) -> serde_json::Value {
    let bytes = scripted(case, "confirm.findings_bytes", 0, 0);
    json!({"hint": "raise backlog", "rows": ["f".repeat(usize::try_from(bytes).unwrap_or(0))]})
}

fn confirm(case: &Path, root: &Path, index: usize, code: u64) -> u64 {
    let window = complete_lines(&root.join("suspects.jsonl"));
    let pause = scripted(case, "confirm.ms", index, 0);
    wait(Instant::now() + Duration::from_millis(pause));
    let hold = case.join("confirm.hold");
    wait_until(
        Instant::now() + Duration::from_secs(120),
        Duration::from_millis(10),
        || !hold.exists(),
    );
    let backlog = code == 4 && scripted(case, "confirm.backlog", index, 0) == 1;
    if code == 0 || backlog {
        let dir = root.join("confirm");
        sim_host::file::private_dir(&dir.join("state")).expect("the confirm directory is created");
        sim_host::file::replace(&dir.join("confirmed"), window.to_string().as_bytes())
            .expect("confirmed is written");
    }
    if code == 0 {
        let dispatch =
            word(case, "confirm.dispatch", index).unwrap_or_else(|| "queue_empty".into());
        let filler = if case.join("confirm.big").exists() {
            "x".repeat(200_000)
        } else {
            String::new()
        };
        println!(
            "{}",
            json!({"dispatch": dispatch, "refusals": [], "rejections": [],
                   "findings": {"filler": filler, "listing": findings(case)}})
        );
        if scripted(case, "confirm.block_state", index, 0) == 1 {
            let state = root
                .parent()
                .and_then(Path::parent)
                .expect("the root is under the state directory");
            fs::create_dir(state.join(".state.json.staged"))
                .expect("a directory blocks the state replacement");
        }
    } else if backlog {
        println!(
            "{}",
            json!({"dispatch": "held", "refusals": [BACKLOG], "rejections": [],
                   "findings": findings(case)})
        );
        eprintln!("campaign confirm: {BACKLOG}");
        if scripted(case, "confirm.lose_err", index, 0) == 1 {
            let state = root
                .parent()
                .and_then(Path::parent)
                .expect("the root is under the state directory");
            fs::remove_file(state.join("logs/confirm.err")).expect("the error log is removed");
        }
    } else {
        eprintln!("campaign confirm: a scripted hold with code {code}; raise backlog");
    }
    code
}

pub fn encode64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = [0u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let indices = [
            group[0] >> 2,
            ((group[0] & 0x03) << 4) | (group[1] >> 4),
            ((group[1] & 0x0f) << 2) | (group[2] >> 6),
            group[2] & 0x3f,
        ];
        for (position, index) in indices.iter().enumerate() {
            if position <= chunk.len() {
                text.push(char::from(ALPHABET[usize::from(*index)]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

pub fn digest64(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let digest: [u8; 32] = sha2::Sha256::digest(bytes).into();
    encode64(&digest)
}

pub fn checksum_path(bucket: &Path, key: &str) -> PathBuf {
    bucket.join(".checksums").join(key)
}

fn aws(case: &Path, args: &[String]) -> u64 {
    let op = args
        .iter()
        .position(|arg| arg == "s3api")
        .and_then(|index| args.get(index + 1))
        .cloned()
        .unwrap_or_default();
    let key = flag(args, "--key").unwrap_or_default();
    let began = now_ms();
    log(
        case,
        &json!({"event": "call", "command": "aws", "op": op, "key": key, "t": began,
                "unix_ms": unix_ms(),
                "once": args.iter().any(|arg| arg == "--if-none-match"),
                "range": flag(args, "--range"), "max_items": flag(args, "--max-items"),
                "prefix": flag(args, "--prefix"), "if_match": flag(args, "--if-match"),
                "token": flag(args, "--starting-token")}),
    );
    // `aws.hang.prefix` and `aws.fail.prefix` hold a key prefix whose
    // calls hang or fail while every other key answers, and
    // `aws.hang.list-prefix` and `aws.fail.list-prefix` do the same for the
    // listings of a prefix under theirs; a hung call logs
    // a `hang` event before it sleeps. `aws.nowrite.prefix` makes a
    // get-object under its prefix exit 0 and write no file, and
    // `aws.nonregular.prefix` makes one exit 0 with a directory at its
    // output path.
    let listed = flag(args, "--prefix");
    let under = |name: &str| {
        let (control, named) = match &listed {
            Some(listed) => (name.replace(".prefix", ".list-prefix"), listed),
            None => (name.to_owned(), &key),
        };
        fs::read_to_string(case.join(control))
            .is_ok_and(|prefix| !prefix.trim().is_empty() && named.starts_with(prefix.trim()))
    };
    if case.join("aws.hang").exists() || under("aws.hang.prefix") {
        log(
            case,
            &json!({"event": "hang", "command": "aws", "op": op, "key": key, "t": now_ms()}),
        );
        std::thread::sleep(Duration::from_secs(600));
    }
    let failed = [
        "aws.fail".to_owned(),
        format!("aws.fail.{op}"),
        format!("aws.fail.{op}.{}", key.replace('/', "_")),
    ];
    if failed.iter().any(|name| case.join(name).exists()) || under("aws.fail.prefix") {
        if op == "put-object" && key == sim_host::publish::RECORD {
            let body = flag(args, "--body").and_then(|path| fs::read(path).ok());
            log(
                case,
                &json!({"event": "failed", "command": "aws", "key": key, "t": now_ms(),
                        "body": body.and_then(|body| serde_json::from_slice::<Value>(&body).ok())}),
            );
        }
        eprintln!(
            "\nCould not connect to the endpoint URL: \"https://sims.s3.amazonaws.com/{key}\""
        );
        return 255;
    }
    let bucket = case.join("bucket");
    let object = bucket.join(&key);
    let checksum = checksum_path(&bucket, &key);
    match op.as_str() {
        "put-object" => {
            if let Some(delay) =
                fs::read_to_string(case.join(format!("aws.delay.{}", key.replace('/', "_"))))
                    .ok()
                    .and_then(|delay| delay.trim().parse().ok())
            {
                std::thread::sleep(Duration::from_millis(delay));
            }
            let once = args.iter().any(|arg| arg == "--if-none-match");
            // A create-once put under the prefix in `aws.collide.prefix`
            // finds another object at its key, which the fake stores first;
            // the control then leaves, so later puts proceed. One under
            // `aws.echo.prefix` finds its own body stored, as a retry past a
            // lost reply does.
            let collide = case.join("aws.collide.prefix");
            let planted = if once && under("aws.collide.prefix") {
                let _ = fs::remove_file(&collide);
                Some(b"{\"another\": true}".to_vec())
            } else if once && under("aws.echo.prefix") {
                Some(fs::read(flag(args, "--body").unwrap_or_default()).expect("the body reads"))
            } else {
                None
            };
            if let Some(planted) = planted
                && !object.exists()
            {
                for path in [&object, &checksum] {
                    fs::create_dir_all(path.parent().expect("a parent")).expect("the prefix");
                }
                fs::write(&object, &planted).expect("the planted object");
                fs::write(&checksum, digest64(&planted)).expect("its checksum");
            }
            if once && object.exists() {
                eprintln!(
                    "\naws: [ERROR]: An error occurred (PreconditionFailed) when calling the PutObject operation: At least one of the pre-conditions you specified did not hold"
                );
                return 254;
            }
            let body = fs::read(flag(args, "--body").unwrap_or_default()).expect("the body reads");
            for path in [&object, &checksum] {
                fs::create_dir_all(path.parent().expect("a parent")).expect("the prefix");
            }
            let staged = object.with_extension("staged");
            fs::write(&staged, &body).expect("the object is written");
            fs::rename(&staged, &object).expect("the object is placed");
            if flag(args, "--checksum-algorithm").as_deref() == Some("SHA256") {
                fs::write(&checksum, digest64(&body)).expect("the checksum is recorded");
            } else {
                let _ = fs::remove_file(&checksum);
            }
            // Puts under the key prefix in `aws.stall.prefix` store the
            // object, then pause for 600 seconds to simulate a lost reply.
            if under("aws.stall.prefix") {
                std::thread::sleep(Duration::from_secs(600));
            }
            if key == sim_host::publish::RECORD {
                // `work` is what the work directory of the case's
                // publisher, `publisher/publish` under the case's
                // directory, is while the record is put: the fixture's
                // own path, whatever file the publisher names as the
                // record's body, and the entry itself, so a link there is
                // neither an absent directory nor an empty one. The
                // publisher starts no further pass until this put has
                // answered, so the reading is of the pass that the record
                // names.
                let dir = case.join("publisher/publish");
                let work = match fs::symlink_metadata(&dir) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => "absent",
                    Err(_) => "unread",
                    Ok(entry) if !entry.is_dir() => "no directory",
                    Ok(_) => match fs::read_dir(&dir) {
                        Ok(mut entries) => match entries.next() {
                            Some(Ok(_)) => "entries",
                            Some(Err(_)) => "unread",
                            None => "empty",
                        },
                        Err(_) => "unread",
                    },
                };
                log(
                    case,
                    &json!({"event": "stored", "command": "aws", "key": key, "t": now_ms(),
                            "body": serde_json::from_slice::<Value>(&body).ok(), "work": work}),
                );
            }
            // A put that stored its object logs a `done` event as its last
            // act before its reply, with the `t` of its call as `began`, so
            // a case reads how long the put took and when it ended. The
            // event marks the stored object and not the end of the caller's
            // upload: the reply, this process's exit and the caller's
            // collection of both follow it.
            log(
                case,
                &json!({"event": "done", "command": "aws", "op": op, "key": key,
                        "began": began, "t": now_ms(), "unix_ms": unix_ms()}),
            );
            println!("{}", json!({"ChecksumSHA256": digest64(&body)}));
            0
        }
        "get-object" => {
            // `aws.stamp.<key>` gives the object's age in seconds at the
            // start of each `get-object`, whenever the case began.
            let stamp = case.join(format!("aws.stamp.{}", key.replace('/', "_")));
            if let Some(age) = fs::read_to_string(stamp)
                .ok()
                .and_then(|age| age.trim().parse::<u64>().ok())
            {
                let stored = fs::read(&object).expect("the stamped object reads");
                let mut stored: Value =
                    serde_json::from_slice(&stored).expect("the stamped object parses");
                stored["written"] = json!(unix_ms() / 1_000 - age);
                let stored = stored.to_string();
                fs::write(&object, &stored).expect("the stamped object is written");
                fs::write(&checksum, digest64(stored.as_bytes())).expect("its checksum");
            }
            let delays = [
                "aws.delay".to_owned(),
                format!("aws.delay.{}", key.replace('/', "_")),
            ];
            for delay in delays.iter().filter_map(|name| {
                fs::read_to_string(case.join(name))
                    .ok()
                    .and_then(|delay| delay.trim().parse().ok())
            }) {
                std::thread::sleep(Duration::from_millis(delay));
            }
            if under("aws.nowrite.prefix") {
                println!("{{}}");
                return 0;
            }
            if under("aws.nonregular.prefix") {
                fs::create_dir(args.last().expect("an output file")).expect("a directory");
                println!("{{}}");
                return 0;
            }
            let Ok(mut body) = fs::read(&object) else {
                eprintln!(
                    "\naws: [ERROR]: An error occurred (NoSuchKey) when calling the GetObject operation: The specified key does not exist."
                );
                return 254;
            };
            if let Some(etag) = flag(args, "--if-match")
                && etag != format!("\"{}\"", sim_host::file::sha256(&body))
            {
                eprintln!(
                    "\naws: [ERROR]: An error occurred (PreconditionFailed) when calling the GetObject operation: At least one of the pre-conditions you specified did not hold"
                );
                return 254;
            }
            if flag(args, "--checksum-mode").as_deref() == Some("ENABLED")
                && let Ok(digest) = fs::read_to_string(&checksum)
                && digest != digest64(&body)
            {
                eprintln!(
                    "\naws: [ERROR]: Expected checksum {digest} did not match calculated checksum"
                );
                return 255;
            }
            if let Some(range) = flag(args, "--range") {
                let end: usize = range
                    .strip_prefix("bytes=0-")
                    .and_then(|end| end.parse().ok())
                    .expect("a range from byte 0");
                if body.is_empty() {
                    eprintln!(
                        "\nAn error occurred (InvalidRange) when calling the GetObject operation: The requested range is not satisfiable"
                    );
                    return 254;
                }
                body.truncate(end.saturating_add(1));
            }
            let output = args.last().expect("an output file");
            fs::write(output, body).expect("the download is written");
            // `aws.hold.key` names a key whose next download, once written,
            // renames the control to `aws.held` and returns when the case
            // has removed that file, or after 10 seconds. So the case acts
            // between the write of a download and its return. Later
            // downloads do not hold.
            let held = case.join("aws.held");
            if fs::read_to_string(case.join("aws.hold.key")).is_ok_and(|named| named.trim() == key)
                && fs::rename(case.join("aws.hold.key"), &held).is_ok()
            {
                let until = Instant::now() + Duration::from_secs(10);
                while held.exists() && Instant::now() < until {
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
            println!("{{}}");
            0
        }
        "head-object" => {
            let Ok(body) = fs::read(&object) else {
                eprintln!(
                    "\nAn error occurred (404) when calling the HeadObject operation: Not Found"
                );
                return 254;
            };
            let length = if case.join("aws.huge").exists() && key.starts_with("builds/") {
                u64::MAX / 4
            } else {
                body.len() as u64
            };
            let mut head = json!({"ContentLength": length,
                                  "ETag": format!("\"{}\"", sim_host::file::sha256(&body))});
            if flag(args, "--checksum-mode").as_deref() == Some("ENABLED")
                && let Ok(digest) = fs::read_to_string(&checksum)
            {
                let digest = if case
                    .join(format!("aws.badsum.{}", key.replace('/', "_")))
                    .exists()
                {
                    digest64(b"other bytes")
                } else {
                    digest
                };
                head["ChecksumSHA256"] = json!(digest);
                head["ChecksumType"] = json!("FULL_OBJECT");
            }
            println!("{head}");
            0
        }
        "list-objects-v2" => {
            let token = flag(args, "--starting-token").unwrap_or_default();
            let prefix = flag(args, "--prefix").unwrap_or_default();
            let canned = format!("aws.listing.{}{token}", prefix.replace('/', "_"));
            if let Ok(page) = fs::read_to_string(case.join(canned)) {
                print!("{page}");
                return 0;
            }
            let mut keys = Vec::new();
            let mut pending = vec![bucket.clone()];
            while let Some(dir) = pending.pop() {
                for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        pending.push(path);
                    } else {
                        let key = path
                            .strip_prefix(&bucket)
                            .expect("under the bucket")
                            .to_string_lossy()
                            .into_owned();
                        if key.starts_with(&prefix) && !key.ends_with(".staged") {
                            keys.push(key);
                        }
                    }
                }
            }
            keys.sort();
            if case.join("aws.reverse").exists() {
                keys.reverse();
            }
            if keys.is_empty() {
                return 0;
            }
            let page = fs::read_to_string(case.join("aws.page"))
                .ok()
                .and_then(|page| page.trim().parse().ok())
                .into_iter()
                .chain(flag(args, "--max-items").and_then(|items| items.parse().ok()))
                .min()
                .unwrap_or(usize::MAX);
            let start: usize = flag(args, "--starting-token")
                .map_or(0, |token| token.parse().expect("a token the fake printed"));
            let end = start.saturating_add(page).min(keys.len());
            let contents: Vec<Value> = keys[start..end]
                .iter()
                .map(|key| {
                    let body = fs::read(bucket.join(key)).expect("an object");
                    json!({"Key": key, "Size": body.len(),
                           "ETag": format!("\"{}\"", sim_host::file::sha256(&body))})
                })
                .collect();
            let mut listing = json!({"Contents": contents});
            if end < keys.len() {
                listing["NextToken"] = json!(end.to_string());
            }
            println!("{listing}");
            0
        }
        _ => 252,
    }
}

fn git(case: &Path, args: &[String]) -> u64 {
    log(
        case,
        &json!({"event": "call", "command": "git", "args": args, "t": now_ms(),
                "cwd": std::env::current_dir().ok()}),
    );
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        // The remote's head is `git.head`; only a fetch of `verified` from
        // `origin` moves `origin/verified`, kept in `git.fetched`.
        [
            "fetch",
            "--no-tags",
            "origin",
            "refs/heads/verified:refs/remotes/origin/verified",
        ] => {
            if let Ok(failure) = fs::read_to_string(case.join("git.fetch.fail")) {
                log(
                    case,
                    &json!({"event": "fetch-failed", "command": "git", "t": now_ms()}),
                );
                if failure == "lock" {
                    eprintln!("From origin");
                    eprintln!("error: cannot lock ref 'refs/remotes/origin/verified'");
                    eprintln!(
                        " ! [new branch] verified -> origin/verified (unable to update local ref)"
                    );
                    eprintln!("Auto packing the repository for optimum performance.");
                    eprintln!("error: task 'gc' failed");
                    return 1;
                }
                eprintln!("fatal: unable to access the remote");
                eprintln!("Auto packing the repository for optimum performance.");
                return 128;
            }
            let remote = head(case);
            let tracking = case.join("git.fetched");
            if let Ok(refused) = fs::read_to_string(case.join("git.rewind"))
                && let Ok(local) = fs::read_to_string(&tracking)
                && refused == format!("{local} {remote}")
            {
                log(
                    case,
                    &json!({"event": "rewind-refused", "command": "git", "t": now_ms()}),
                );
                eprintln!(" ! [rejected] verified -> origin/verified (non-fast-forward)");
                eprintln!("Auto packing the repository for optimum performance.");
                return 1;
            }
            fs::write(tracking, remote).expect("the fetched head");
        }
        ["fetch", ..] => {
            eprintln!("fatal: the fake fetches only verified from origin");
            return 128;
        }
        [
            "rev-parse",
            "--verify",
            "refs/remotes/origin/verified^{commit}",
        ] => match fs::read_to_string(case.join("git.fetched")) {
            Ok(fetched) => println!("{}", fetched.trim()),
            Err(_) => {
                eprintln!("fatal: ambiguous argument 'origin/verified': unknown revision");
                return 128;
            }
        },
        ["rev-parse", ..] => {
            eprintln!("fatal: the fake resolves only origin/verified");
            return 128;
        }
        ["status", ..] => print!(
            "{}",
            fs::read_to_string(case.join("git.dirty")).unwrap_or_default()
        ),
        ["checkout", ..] => {
            let target = args.last().expect("a commit");
            fs::write(case.join("checkout.head"), target).expect("the checkout");
        }
        _ => {}
    }
    0
}

fn cargo(case: &Path, args: &[String]) -> u64 {
    let index = ordinal(case, "cargo");
    log(
        case,
        &json!({"event": "call", "command": "cargo", "args": args, "t": now_ms(),
                "head": checked_out(case)}),
    );
    let code = scripted(case, "cargo.codes", index, 0);
    let hold = case.join("cargo.hold");
    wait_until(
        Instant::now() + Duration::from_secs(120),
        Duration::from_millis(10),
        || !hold.exists(),
    );
    if code != 0 {
        eprintln!("error: could not compile `campaign-supervisor`");
        return code;
    }
    if case.join("cargo.empty").exists() {
        return 0;
    }
    let release = std::env::current_dir()
        .expect("a directory")
        .join("target/release");
    fs::create_dir_all(&release).expect("the target directory");
    let program = release.join("campaign");
    let _ = fs::remove_file(&program);
    // `cargo.native` makes the build's `campaign` this executable under
    // that name: a native program of megabytes whose bytes are no text,
    // where every other build's is the launcher.
    if case.join("cargo.native").exists() {
        std::os::unix::fs::symlink(std::env::current_exe().expect("this executable"), &program)
            .expect("the built campaign");
    } else {
        write_launcher(&program);
    }
    0
}
