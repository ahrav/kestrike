//! A window is this test executable started again for one case alone.
//! [`ROLE`] names the window's start directory.
//! A window that claims its start runs the part of the case that the directory's name gives.

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::restart::{
    Start, started_again, waitable, without_token, without_token_under, without_token_with,
};

pub(crate) const ROLE: &str = "KESTRIKE_FIS_WINDOW";

pub(crate) const PATH: &str = "/usr/bin:/bin";

const CLAIMED: &str = "the window claimed its start: ";

const WHOLE: &str = "quoted";

const PASSED: &str = "the window passed: ";

pub(crate) fn role() -> Option<String> {
    static CLAIM: OnceLock<Option<String>> = OnceLock::new();
    CLAIM
        .get_or_init(|| {
            let place = started_again(ROLE)?;
            let role = place
                .file_name()
                .expect("the directory is named by the role");
            let role = role.to_str().expect("a role is UTF-8").to_owned();
            println!("{CLAIMED}{role}");
            Some(role)
        })
        .clone()
}

/// `window` starts the case `name` under `/usr/bin/env` with `options`. Its environment holds
/// [`ROLE`], [`PATH`], `TMPDIR` and `env` alone, its standard input is the null device, and its output
/// is captured.
pub(crate) fn window(name: &str, role: &str, options: &[&str], env: &[(&str, &str)]) -> Output {
    window_with_input(name, role, options, env, Stdio::null())
}

/// `window_with_input` starts the case as [`window`] does, with `stdin` as its standard input.
pub(crate) fn window_with_input(
    name: &str,
    role: &str,
    options: &[&str],
    env: &[(&str, &str)],
    stdin: Stdio,
) -> Output {
    started(name, role, options, env, stdin)
}

/// `window_with_paths` starts the case as [`window`] does, with each value of `env` passed as
/// its bytes, so a path that is no UTF-8 reaches the window as it is.
pub(crate) fn window_with_paths(
    name: &str,
    role: &str,
    options: &[&str],
    env: &[(&str, &OsStr)],
) -> Output {
    started(name, role, options, env, Stdio::null())
}

fn started<V: AsRef<OsStr>>(
    name: &str,
    role: &str,
    options: &[&str],
    env: &[(&str, V)],
    stdin: Stdio,
) -> Output {
    let mut command = Command::new("/usr/bin/env");
    command
        .args(options)
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .env_clear()
        .env("PATH", PATH)
        .env("TMPDIR", std::env::temp_dir())
        .envs(env.iter().map(|(name, value)| (name, value.as_ref())))
        .stdin(stdin);
    let start = Start::named(&mut command, ROLE, role);
    let output = waited(command, name, role);
    if role != WHOLE {
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            start.taken() && stdout.contains(&format!("{CLAIMED}{role}\n")),
            "the window {role} of {name} claimed no start: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
    output
}

const WINDOW: Duration = Duration::from_secs(300);

fn waited(mut command: Command, name: &str, role: &str) -> Output {
    let shown = format!("the window {role} of {name}");
    if let Err(reason) = waitable() {
        panic!("{shown} is not started: {reason}");
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the window starts");
    let drain = |mut stream: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).map(|_| bytes)
        })
    };
    let stdout = drain(Box::new(child.stdout.take().expect("piped")));
    let stderr = drain(Box::new(child.stderr.take().expect("piped")));
    let begun = Instant::now();
    let status = loop {
        let ended = child.try_wait().expect("the window is waited for");
        if let Some(status) = ended
            && stdout.is_finished()
            && stderr.is_finished()
        {
            break status;
        }
        if begun.elapsed() > WINDOW {
            let killed = ended.is_none().then(|| child.kill());
            let until = Instant::now() + Duration::from_secs(30);
            let mut end = ended;
            while end.is_none() && Instant::now() < until {
                end = child.try_wait().ok().flatten();
                std::thread::sleep(Duration::from_millis(5));
            }
            let streams = (stdout.is_finished(), stderr.is_finished());
            std::thread::spawn(move || child.wait());
            panic!(
                "{shown} ran past {WINDOW:?}; kill {killed:?}, end {end:?}, streams ended {streams:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let read = |reader: std::thread::JoinHandle<std::io::Result<Vec<u8>>>| {
        reader
            .join()
            .expect("the reader ends")
            .expect("the window's stream reads")
    };
    Output {
        status,
        stdout: read(stdout),
        stderr: read(stderr),
    }
}

/// `passed` fails the case unless the window's run passed its one test.
pub(crate) fn passed(role: &str, output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{role}: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    println!("{PASSED}{role}");
}

/// Whether this process ignores `signal`, read from `/proc/self/status`.
pub(crate) fn ignores(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status names the ignored signals");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    mask & (1 << (signal - 1)) != 0
}

/// `nocldwait` gives SIGCHLD of this process its default action with `SA_NOCLDWAIT`, under which the
/// kernel reaps each child as it ends and a wait for one fails with `ECHILD`. The action is the whole
/// process's, so a case calls `nocldwait` inside a window, behind every child the window itself waits
/// for.
pub(crate) fn nocldwait() {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The new
    // action outlives the call, and the null old action makes `sigaction` write nothing back.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        action.sa_flags = libc::SA_NOCLDWAIT;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(
        status,
        0,
        "SIGCHLD's action is set: {}",
        std::io::Error::last_os_error()
    );
    assert!(!ignores(libc::SIGCHLD), "SIGCHLD keeps its default action");
}

/// The count of SIGCHLD signals [`note_child`] handled.
static CHILDREN: AtomicUsize = AtomicUsize::new(0);

/// The `si_code` of the last SIGCHLD that [`note_child`] handled.
static CHILD_CODE: AtomicI32 = AtomicI32::new(0);

/// The `si_status` of the last SIGCHLD that [`note_child`] handled.
static CHILD_STATUS: AtomicI32 = AtomicI32::new(0);

extern "C" fn note_child(_: libc::c_int, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
    // SAFETY: the kernel passes a handler installed with `SA_SIGINFO` a valid `siginfo_t`, and for
    // SIGCHLD that record holds the child's status. The handler stores into atomics alone.
    let (code, status) = unsafe { ((*info).si_code, (*info).si_status()) };
    CHILD_CODE.store(code, Ordering::SeqCst);
    CHILD_STATUS.store(status, Ordering::SeqCst);
    CHILDREN.fetch_add(1, Ordering::SeqCst);
}

/// `watch_children` installs [`note_child`] as the process-wide SIGCHLD handler and leaves each
/// child waitable. A case calls `watch_children` inside a window because the handler applies
/// process-wide.
pub(crate) fn watch_children() {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The
    // handler has the signature `SA_SIGINFO` names and stays for the life of the process, and the
    // null old action makes `sigaction` write nothing back.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = note_child as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_NOCLDSTOP;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(
        status,
        0,
        "SIGCHLD's handler is installed: {}",
        std::io::Error::last_os_error()
    );
}

/// The count of children [`note_child`] has seen end.
pub(crate) fn children() -> usize {
    CHILDREN.load(Ordering::SeqCst)
}

/// `child_ended` waits up to 60 s for [`children`] to pass `seen`, then returns the `si_code` and
/// the `si_status` of the last child that ended. The caller starts one child at a time, so that
/// child is the one counted.
pub(crate) fn child_ended(seen: usize) -> (i32, i32) {
    let begun = Instant::now();
    while children() <= seen {
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "no child ended behind the {seen} seen before"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    (
        CHILD_CODE.load(Ordering::SeqCst),
        CHILD_STATUS.load(Ordering::SeqCst),
    )
}

const PARENTS: [&str; 21] = [
    "fis_controller::aws::a_call_gives_the_stand_in_its_words_and_the_caller_s_environment",
    "fis_controller::aws::an_ignored_sigchld_gives_no_reply_before_the_stand_in_runs",
    "fis_controller::aws::a_sigchld_action_with_sa_nocldwait_gives_no_reply_before_the_stand_in_runs",
    "fis_controller::aws::the_aws_child_reads_the_caller_s_standard_input",
    "fis_controller::aws::the_aws_child_starts_with_the_caller_s_disposition_of_sigxfsz",
    "fis_controller::aws::the_stand_in_and_the_mappings_sentence_hold_under_a_temporary_directory_of_any_name",
    "fis_controller::lane_case::a_start_under_an_auto_reaping_sigchld_is_refused_and_starts_no_case",
    "fis_controller::lane_case::a_case_the_kernel_reaped_is_lost_and_gets_no_signal",
    "fis_controller::lane_case::the_real_case_inherits_the_controller_s_standard_input",
    "fis_controller::run::a_run_under_an_auto_reaping_sigchld_is_refused_at_its_entry",
    "fis_controller::run::a_new_case_log_takes_mode_0644",
    "fis_controller::lane_case::the_real_case_runs_under_the_start_s_environment_alone",
    "fis_controller::aws::a_limit_past_the_call_s_range_starts_the_child_and_reaps_it_ahead_of_the_overflow",
    "fis_controller::run::the_seam_s_own_close_leaves_the_number_of_the_case_s_log_vacant",
    "fis_controller::tool::the_tool_s_root_leaves_sigterm_and_sigint_caught_and_sigxfsz_ignored",
    "fis_controller::entry_lines::a_controller_that_cannot_start_or_reap_a_child_starts_no_lane_and_reads_no_revision",
    "fis_controller::tool::a_file_placed_at_a_standard_descriptor_is_put_back_when_the_case_unwinds",
    "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_2_takes_no_write",
    "fis_controller::tool::the_tool_s_root_exits_120_where_descriptor_1_takes_no_write",
    "fis_controller::run::the_refusal_of_an_absent_mappings_file_holds_under_a_directory_named_with_an_apostrophe",
    OWN,
];

const OWN: &str = "fis_support::window::a_window_reads_its_role_from_the_directory_of_its_token";

#[test]
fn a_window_reads_its_role_from_the_directory_of_its_token() {
    if let Some(own) = role() {
        assert_eq!(own, "own");
        assert_eq!(role().as_deref(), Some("own"), "a second read");
        return;
    }
    let output = window(OWN, "own", &[], &[]);
    passed("own", &output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(&format!("{CLAIMED}own\n")), "{stdout}");
}

#[test]
fn a_window_that_claims_no_start_is_not_credited() {
    let refused = std::panic::catch_unwind(|| window(OWN, "own", &["-u", ROLE], &[]))
        .expect_err("the window ran the case's own rows");
    let message = refused
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.starts_with(&format!("the window own of {OWN} claimed no start: ")),
        "{message}"
    );
    assert!(message.contains("1 passed"), "{message}");
    let whole = window(OWN, WHOLE, &["-u", ROLE], &[]);
    passed(OWN, &whole);
}

#[test]
fn the_window_variable_without_a_token_still_starts_each_window() {
    for case in PARENTS {
        let ran = without_token(case, &[ROLE]);
        let stdout = ran.passed();
        assert!(stdout.contains(PASSED), "{}", ran.shown);
        assert!(!stdout.contains(CLAIMED), "{}", ran.shown);
    }
    for (case, role) in [(PARENTS[0], "words"), (PARENTS[3], "stdin")] {
        let ran = without_token_with(case, &[], &[(ROLE, role)]);
        let stdout = ran.passed();
        assert_eq!(stdout.matches(PASSED).count(), 1, "{}", ran.shown);
        assert!(!stdout.contains(CLAIMED), "{}", ran.shown);
    }
}

#[test]
fn a_case_started_with_sigchld_ignored_fails_ahead_of_its_first_child_and_names_sigchld() {
    let rows: [(&str, &[&str], &str); 2] = [
        (
            PARENTS[12],
            &[ROLE],
            "is not started: SIGCHLD is ignored, so the kernel reaps the child",
        ),
        (
            "fis_controller::entry::the_stand_ins_named_to_aws_and_lane_split_back_to_their_whole_paths",
            &[],
            "is not written: SIGCHLD is ignored, so the kernel reaps the child",
        ),
    ];
    for (case, variables, sentence) in rows {
        let ran = without_token_under(case, variables, &["--ignore-signal=CHLD"]);
        assert_eq!(ran.output.status.code(), Some(101), "{}", ran.shown);
        assert!(ran.shown.contains(sentence), "{}", ran.shown);
        let control = without_token_under(case, variables, &["--default-signal=CHLD"]);
        control.succeeded();
    }
}
