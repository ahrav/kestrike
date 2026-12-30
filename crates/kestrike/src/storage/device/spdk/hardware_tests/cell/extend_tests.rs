use std::ffi::OsStr;
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::binding::{Binder, Host, OwnerLock, admitted_volume, spawn_quiet};
use super::binding_tests::{Bound, SERIAL, UNRESTORED, locked};
use super::commands::{Hand, Unit, custody_held, released, stop_run, taken, unwound};
use super::commands_tests::state_scratch;
use super::exercise::{record_name, start_record};
use super::exercise_tests::base;
use super::extend::{Extending, NOTIFY_SOCKET, ask, period};
use super::measure::{clock_us, inside};
use super::owner_tests::Scratch;
use super::state;
use super::tools::Watched;
use super::units::{
    Elsewhere, Listing, Live, Policy, Stopped, Units, cased_words, stop_timeout_ms, unit_name,
};

const TICK: Duration = Duration::from_millis(5);
const PATIENCE: Duration = Duration::from_secs(60);

fn bound_in(scratch: &Scratch) -> (UnixDatagram, std::path::PathBuf) {
    let path = scratch.path().join("notify");
    let socket = UnixDatagram::bind(&path).unwrap();
    socket.set_nonblocking(true).unwrap();
    (socket, path)
}

fn heard(socket: &UnixDatagram, least: usize) -> Vec<String> {
    let (began, mut datagrams, mut bytes) = (Instant::now(), Vec::new(), [0u8; 64]);
    loop {
        while let Ok(read) = socket.recv(&mut bytes) {
            datagrams.push(String::from_utf8(bytes[..read].to_vec()).unwrap());
        }
        if datagrams.len() >= least || began.elapsed() >= PATIENCE {
            return datagrams;
        }
        std::thread::sleep(TICK);
    }
}

#[test]
fn an_ask_names_the_stop_timeout_and_repeats_each_quarter_of_it_or_each_second() {
    for (limit_s, period_ms, asked) in [
        (1, 125, "EXTEND_TIMEOUT_USEC=500000"),
        (2, 250, "EXTEND_TIMEOUT_USEC=1000000"),
        (8, 1_000, "EXTEND_TIMEOUT_USEC=4000000"),
        (60, 1_000, "EXTEND_TIMEOUT_USEC=30000000"),
        (160, 1_000, "EXTEND_TIMEOUT_USEC=80000000"),
        (604_800, 1_000, "EXTEND_TIMEOUT_USEC=302400000000"),
    ] {
        let timeout = Duration::from_millis(stop_timeout_ms(limit_s));
        let period = period(timeout);
        assert_eq!(period, Duration::from_millis(period_ms), "limit {limit_s}");
        assert_eq!(ask(timeout), asked, "limit {limit_s}");
        assert!(period * 4 <= timeout, "limit {limit_s}");
    }
}

#[test]
fn the_asks_begin_at_once_repeat_each_period_and_end_with_the_value() {
    let scratch = state_scratch();
    let (socket, path) = bound_in(&scratch);
    let timeout = Duration::from_millis(80);
    let extending = Extending::begin(Some(path.as_os_str()), timeout).unwrap();
    let asked = ask(timeout);
    assert_eq!(asked, "EXTEND_TIMEOUT_USEC=80000");
    let mut bytes = [0u8; 64];
    let first = socket.recv(&mut bytes).unwrap();
    assert_eq!(&bytes[..first], asked.as_bytes(), "the first ask");
    let repeated = heard(&socket, 3);
    assert!(repeated.len() >= 3, "{repeated:?}");
    assert!(repeated.iter().all(|datagram| *datagram == asked));
    assert_eq!(extending.ended(), None);
    heard(&socket, 0);
    std::thread::sleep(period(timeout) * 10);
    assert_eq!(heard(&socket, 0), Vec::<String>::new());
}

#[test]
fn an_ask_reaches_an_abstract_socket_named_behind_an_at_sign() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::SocketAddr;
    let scratch = Scratch::new();
    let root = scratch.path().file_name().unwrap().to_str().unwrap();
    let name = format!("kestrike-cell-extend-{root}");
    let address = SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
    let socket = UnixDatagram::bind_addr(&address).unwrap();
    socket.set_nonblocking(true).unwrap();
    let named = format!("@{name}");
    let timeout = Duration::from_secs(8);
    let extending = Extending::begin(Some(OsStr::new(&named)), timeout).unwrap();
    assert_eq!(heard(&socket, 1), ["EXTEND_TIMEOUT_USEC=8000000"]);
    assert_eq!(extending.ended(), None);
}

#[test]
fn a_begin_with_no_socket_address_or_a_timeout_under_a_microsecond_starts_no_asks() {
    use std::io::ErrorKind;
    let scratch = state_scratch();
    let timeout = Duration::from_secs(8);
    let begun = |named: Option<&str>, timeout| {
        let begun = Extending::begin(named.map(OsStr::new), timeout);
        begun.map(drop).map_err(|error| error.kind())
    };
    assert_eq!(begun(None, timeout), Err(ErrorKind::NotFound));
    for named in ["", "@", "notify", "run/systemd/notify"] {
        let refused = begun(Some(named), timeout);
        assert_eq!(refused, Err(ErrorKind::InvalidInput), "{named}");
    }
    let (socket, path) = bound_in(&scratch);
    let path = path.to_str().unwrap();
    for short in [
        Duration::ZERO,
        Duration::from_nanos(3),
        Duration::from_nanos(999),
    ] {
        let refused = begun(Some(path), short);
        assert_eq!(refused, Err(ErrorKind::InvalidInput), "{short:?}");
    }
    assert_eq!(heard(&socket, 0), Vec::<String>::new());
    let least = Extending::begin(Some(OsStr::new(path)), Duration::from_micros(1)).unwrap();
    assert_eq!(heard(&socket, 1)[0], "EXTEND_TIMEOUT_USEC=1");
    drop(least);
}

#[test]
fn a_first_ask_that_fails_is_counted_and_the_asks_go_on() {
    use std::io::ErrorKind;
    let scratch = state_scratch();
    let timeout = Duration::from_millis(80);
    let absent = scratch.path().join("absent");
    let unheard = Extending::begin(Some(absent.as_os_str()), timeout).unwrap();
    let (count, kind) = unheard.ended().expect("the first ask found no socket");
    assert!(
        count >= 1 && kind == ErrorKind::NotFound,
        "{count} {kind:?}"
    );
    let (socket, path) = bound_in(&scratch);
    let mut fillers = Vec::new();
    let filled = (0..64).any(|_| {
        let filler = UnixDatagram::unbound().unwrap();
        filler.set_nonblocking(true).unwrap();
        let mut sent = 0;
        while filler.send_to(b"filler", &path).is_ok() {
            sent += 1;
        }
        fillers.push(filler);
        sent == 0
    });
    assert!(filled, "the socket's queue fills");
    let began = Instant::now();
    let extending = Extending::begin(Some(path.as_os_str()), timeout).unwrap();
    assert!(
        began.elapsed() < PATIENCE,
        "a begin at a full socket returns"
    );
    let asked = ask(timeout);
    let began = Instant::now();
    while !heard(&socket, 1).contains(&asked) {
        assert!(began.elapsed() < PATIENCE, "an ask behind the drain");
    }
    let (count, kind) = extending
        .ended()
        .expect("the first ask met the full socket");
    assert!(
        count >= 1 && kind == ErrorKind::WouldBlock,
        "{count} {kind:?}"
    );
}

const ROOT: &str = "KESTRIKE_CELL_CASE_HELD_ROOT";
const HELD: &str = "HELD-BEHIND-AN-UNWRITTEN-MARK";
const LIMIT_S: u64 = 4;
const CASE: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::extend_tests::",
    "an_owner_held_behind_an_unwritten_mark_outlives_a_failed_start_s_unwind_and_keeps_its_device",
);

/// `Manager` launches a case of this file as the unit's main process: `CASE`, or the case its caller names. The
/// owner's standard output and error are pipes of the manager's own, so the owner writes to no stream of the
/// harness.
///
/// The manager does at a stop what the launch's words say, as the service manager's pages state them. Under
/// `TimeoutStopSec=infinity` beside `SendSIGKILL=no` it sends the stop signal once, waits for the owner with no
/// bound of its own and sends no kill. Under a finite stop timeout with no `SendSIGKILL=no` it sends SIGKILL at
/// that timeout, which each ask of the owner moves where the launch says `NotifyAccess=main`. It models no other
/// pair of the two words.
///
/// During a panic's unwinding, the manager's drop reports the owner's captured error stream with the failed case.
struct Manager {
    unit: String,
    main: Owner,
    said: Listing,
    erred: Listing,
    socket: UnixDatagram,
    /// The unit's stop timeout, behind which the manager kills: `None` where the launch states none.
    timeout: Option<Duration>,
    notified: bool,
    killed: bool,
    /// The stop requests that reached the manager.
    stops: u32,
}

type Reader<'r> = &'r mut dyn FnMut(Box<dyn std::io::Read + Send>) -> std::io::Result<Listing>;

fn read_over(pipe: Box<dyn std::io::Read + Send>) -> std::io::Result<Listing> {
    Listing::over(pipe)
}

fn property<'w>(words: &'w [String], name: &str) -> Option<&'w str> {
    let named = format!("--property={name}=");
    words.iter().find_map(|word| word.strip_prefix(&named))
}

/// `Owner` attempts to kill and reap the main process on drop, including during unwinding. If `tools::stopped` reports a failure, `Owner` closes the child's input, polls for exit with a `PATIENCE` deadline, and reports both outcomes. On reader refusal, `Manager::launched` returns the `Owner` to the caller.
struct Owner(Child, bool);

impl Owner {
    fn ended(&mut self) -> String {
        if std::mem::replace(&mut self.1, true) {
            let _ = self.0.try_wait();
            return String::new();
        }
        let input = self.0.stdin.take();
        ended_over(&mut self.0, || drop(input), PATIENCE)
    }
}

const END: &str = "the owner's end";

fn refusal(error: &std::io::Error, left: &str) -> String {
    let refused = format!("the owner's reader: {:?}", error.kind());
    match left {
        "" => refused,
        left => format!("{refused}; {left}"),
    }
}

struct Reaping<'c> {
    child: &'c mut dyn Watched,
    limit: Duration,
}

impl Watched for Reaping<'_> {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }

    fn pause(&mut self, most: Duration) {
        self.child.pause(most);
    }

    fn kill(&mut self) -> std::io::Result<()> {
        self.child.kill()
    }

    fn wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let began = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(Some(status));
            }
            if began.elapsed() >= self.limit {
                return Ok(None);
            }
            self.child.pause(TICK);
        }
    }
}

fn ended_over(child: &mut dyn Watched, close: impl FnOnce(), limit: Duration) -> String {
    let mut reaping = Reaping { child, limit };
    let left = super::tools::stopped(END.to_owned(), &mut reaping);
    close();
    if left == END {
        return String::new();
    }
    match reaping.wait() {
        Ok(Some(_)) => format!("{left}; it exited once its input closed"),
        Ok(None) => format!("{left}; unreaped behind its closed input"),
        Err(error) => format!(
            "{left}; unreaped behind its closed input: {:?}",
            error.kind()
        ),
    }
}

impl std::ops::Deref for Owner {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Owner {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let left = self.ended();
        if !left.is_empty() {
            super::said::written(&left);
        }
    }
}

impl Manager {
    fn launched(
        unit: String,
        words: &[String],
        root: &Path,
        read: Reader<'_>,
    ) -> Result<Self, (Owner, String)> {
        Self::launched_as(CASE, unit, words, root, read)
    }

    fn launched_as(
        case: &str,
        unit: String,
        words: &[String],
        root: &Path,
        read: Reader<'_>,
    ) -> Result<Self, (Owner, String)> {
        let timeout = match property(words, "TimeoutStopSec").unwrap() {
            "infinity" => None,
            finite => {
                let millis = finite.strip_suffix("ms").unwrap().parse().unwrap();
                Some(Duration::from_millis(millis))
            }
        };
        let kills = property(words, "SendSIGKILL") != Some("no");
        assert_eq!(
            timeout.is_some(),
            kills,
            "the stand-in models a finite stop timeout with its kill, or neither: {words:?}"
        );
        let notified = property(words, "NotifyAccess") == Some("main");
        let path = root.join("notify");
        let socket = UnixDatagram::bind(&path).unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut owner = Command::new(std::env::current_exe().unwrap());
        owner.args(["--exact", case, "--nocapture", "--test-threads=1"]);
        owner.env(ROOT, root).env_remove(NOTIFY_SOCKET);
        if notified {
            owner.env(NOTIFY_SOCKET, &path);
        }
        let mut quiet = spawn_quiet();
        owner.stdin(Stdio::piped()).stderr(Stdio::piped());
        let spawned = super::binding::spawned(&mut quiet, owner.stdout(Stdio::piped()));
        drop(quiet);
        let mut main = Owner(spawned.unwrap(), false);
        let mut over = |pipe: Box<dyn std::io::Read + Send>, main: &mut Owner| {
            read(pipe).map_err(|error| refusal(&error, &main.ended()))
        };
        let said = match over(Box::new(main.stdout.take().unwrap()), &mut main) {
            Ok(said) => said,
            Err(refused) => return Err((main, refused)),
        };
        let erred = match over(Box::new(main.stderr.take().unwrap()), &mut main) {
            Ok(erred) => erred,
            Err(refused) => return Err((main, refused)),
        };
        Ok(Self {
            unit,
            main,
            said,
            erred,
            socket,
            timeout,
            notified,
            killed: false,
            stops: 0,
        })
    }

    fn awaited(&mut self, mut reached: impl FnMut(&mut Self) -> bool, what: &str) {
        let began = Instant::now();
        while !reached(self) {
            let _ = self.erred.read(Duration::ZERO);
            let said = String::from_utf8_lossy(&self.said.text).into_owned();
            assert!(began.elapsed() < PATIENCE, "{what}: {said}");
            let _ = self.said.read(TICK);
        }
    }

    fn running(&mut self) -> bool {
        self.main.try_wait().unwrap().is_none()
    }

    fn extension(&self) -> Option<Duration> {
        let mut bytes = [0u8; 64];
        let read = self.socket.recv(&mut bytes).ok()?;
        let asked = std::str::from_utf8(&bytes[..read]).ok()?;
        let micros = asked.strip_prefix("EXTEND_TIMEOUT_USEC=")?.parse().ok()?;
        Some(Duration::from_micros(micros))
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let left = self.main.ended();
        let began = Instant::now();
        while !self.erred.ended && began.elapsed() < PATIENCE {
            let _ = self.erred.read(TICK);
        }
        let erred = String::from_utf8_lossy(&self.erred.text);
        if !left.is_empty() {
            super::said::written(&left);
        }
        super::said::written(&format_args!("the owner's error stream: {erred}"));
    }
}

impl Units for Manager {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let state = match self.stops {
            0 => "active",
            _ => "deactivating",
        };
        let live = Live {
            unit: self.unit.clone(),
            state: Some(state.to_owned()),
            named: true,
        };
        Ok(self.running().then_some(live).into_iter().collect())
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        assert_eq!(unit, self.unit);
        self.stops += 1;
        while self.extension().is_some() {}
        if !self.running() {
            return Ok(Stopped::Ended);
        }
        let main = libc::pid_t::try_from(self.main.id()).unwrap();
        // SAFETY: `running()` returned true, so the child remains unreaped and `main` still identifies it.
        assert_eq!(unsafe { libc::kill(main, libc::SIGTERM) }, 0);
        let mut kill_at = self.timeout.map(|timeout| Instant::now() + timeout);
        loop {
            while let Some(extension) = self.extension() {
                if self.notified {
                    kill_at = kill_at.map(|at| at.max(Instant::now() + extension));
                }
            }
            if !self.running() {
                return Ok(Stopped::Ended);
            }
            if kill_at.is_some_and(|at| Instant::now() >= at) {
                self.main.kill().unwrap();
                self.main.wait().unwrap();
                self.killed = true;
                return Ok(Stopped::Ended);
            }
            if !inside(clock_us(), limit_us) {
                return Err(format!(
                    "systemctl stop {unit}: systemctl: unfinished at the limit"
                ));
            }
            std::thread::sleep(TICK);
        }
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<Policy, Elsewhere> {
        Ok(Policy::Unkilled)
    }
}

fn file_size_limit() -> libc::rlimit {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is writable storage for one `rlimit`, which the call fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) },
        0
    );
    limit
}

fn limit_file_size(limit: &libc::rlimit) {
    // SAFETY: `limit` is a valid `rlimit`, which the call reads.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, limit) }, 0);
}

/// A soft `RLIMIT_FSIZE` of zero makes writes that would extend the mark fail with `FileTooLarge`.
fn owner_held(root: &Path) {
    use std::io::{Read, Write};
    assert_eq!(super::tools::limits_as_errors(), Ok(()));
    let _serving = crate::net::serving::Serving::start(Duration::MAX);
    let state = root.join("state");
    let sample = super::binding::Record::sample();
    let (instance, boot) = sample.pair();
    let binder = Binder::new(Host::rooted(root, instance, boot), state.clone());
    let mut base = base(&state);
    base.limit_s = LIMIT_S;
    let lock = OwnerLock::acquire(&state).unwrap();
    let binding = admitted_volume(&lock, (instance, boot), SERIAL, None).unwrap();
    taken(&state, 1, boot, false).unwrap();
    let restored = file_size_limit();
    limit_file_size(&libc::rlimit {
        rlim_cur: 0,
        ..restored
    });
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        limit_file_size(&restored);
    });
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{HELD} {}", std::process::id())
        .and_then(|()| out.flush())
        .unwrap();
    drop(out);
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &clock_us,
        read: &super::measure::kernel_node,
        wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
        stop_asked: &|| false,
        pause: &|delay, _| std::thread::sleep(delay),
    };
    let unproven = super::measure::Stopped::Unproven("a driver's stop is unproven".to_owned());
    assert!(!hand.parted(boot.to_owned(), &binding, unproven, (lock, None)));
    assert!(custody_held(&state, boot), "the hold ends behind the mark");
}

/// `probed` returns the `waitid` result for `owner`, paired with `Some(errno)` on `-1` and `None` otherwise. The probe returns immediately and leaves an exited child waitable. `__WNOTHREAD` restricts the probe to children of the calling thread. If `owner` has been reaped or another thread started `owner`, `probed` returns `(-1, Some(libc::ECHILD))`.
fn probed(owner: u32) -> (libc::c_int, Option<i32>) {
    super::tools_tests::waitable(libc::P_PID, owner, libc::__WNOTHREAD)
}

/// `owner_told` parses the process ID between `HELD` and the next line feed, and returns `None` until that line feed is read.
fn owner_told(said: &[u8]) -> Option<u32> {
    let said = String::from_utf8_lossy(said);
    let (_, behind) = said.split_once(HELD)?;
    let (told, _) = behind.split_once('\n')?;
    told.trim().parse().ok()
}

/// `held_over` reads the owner's standard output until `owner_told` finds a process ID.
///
/// # Errors
///
/// `held_over` propagates read errors from the owner's standard output.
///
/// # Panics
///
/// `held_over` panics if the output ends or `PATIENCE` elapses first.
fn held_over(pipe: Box<dyn std::io::Read + Send>) -> std::io::Result<Listing> {
    let (mut said, began) = (Listing::over(pipe)?, Instant::now());
    while owner_told(&said.text).is_none() {
        let waiting = !said.ended && began.elapsed() < PATIENCE;
        let told = String::from_utf8_lossy(&said.text);
        assert!(waiting, "premise: the owner reaches its hold: {told}");
        said.read(TICK)?;
    }
    Ok(said)
}

fn hasty() -> impl FnMut() -> Option<u64> {
    let mut now = clock_us();
    move || {
        now = now.and_then(|now| now.checked_add(1_000_000));
        now
    }
}

#[derive(Debug, Clone, Copy)]
enum By {
    Start,
    Stop,
}

/// The setup holds the spawn guard around the owner lock it takes and the records it publishes, so no child of
/// the test process is cloned inside those holds. The guard ends with the call: a case launches its owner
/// behind the call, and the launch takes the guard itself.
fn started_on_record() -> (Bound, super::inputs::Base) {
    let _quiet = spawn_quiet();
    let bound = Bound::under(state_scratch(), "nvme");
    let (state, boot) = (bound.state.as_path(), bound.mappings.pair().1);
    let mut base = base(state);
    base.limit_s = LIMIT_S;
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    let held = bound.held();
    state::publish(&held, super::record::IDENTITY, identity.as_bytes()).unwrap();
    let start = start_record(&base, 1, boot, (1, None, None), true);
    state::publish(&held, &record_name("start", 1), start.as_bytes()).unwrap();
    (bound, base)
}

/// The words of the owner's launch that a case hands the stand-in of the service manager.
#[derive(Debug, Clone, Copy)]
enum Launch {
    /// The launch's own words: no stop timeout, and no kill from the manager.
    Own,
    /// The launch's words with a stop timeout of half the case's limit in the place of its two stop properties.
    /// The stand-in kills at that timeout, and only the owner's asks move it.
    Finite,
}

fn held_through_a_stop_of_its_unit(by: By, launch: Launch) {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let (bound, base) = started_on_record();
    let (state, pair) = (bound.state.as_path(), bound.mappings.pair());
    let boot = pair.1;
    // The spawn guard stands around this take of the owner lock and ends ahead of the owner's launch, which
    // takes the guard itself.
    let quiet = spawn_quiet();
    let admitted = admitted_volume(&locked(state), pair, SERIAL, None).unwrap();
    drop(quiet);
    let (binder, record) = (bound.binder(), bound.record());
    assert!(record.is_some(), "premise: the device is bound on record");
    let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
    let unit = unit_name(&base, 1);
    let words = cased_words(
        &unit,
        (&[], &[]),
        "/opt/kestrike-test",
        (CASE, super::subcommands::Started::Case),
    )
    .unwrap();
    let words: Vec<String> = match launch {
        Launch::Own => words,
        Launch::Finite => {
            let finite = format!("--property=TimeoutStopSec={}ms", stop_timeout_ms(LIMIT_S));
            let timed = |word: String| match word.as_str() {
                "--property=TimeoutStopSec=infinity" => finite.clone(),
                _ => word,
            };
            let kept = words
                .into_iter()
                .filter(|word| word != "--property=SendSIGKILL=no");
            kept.map(timed).collect()
        }
    };
    let root = state.parent().unwrap();
    let launched = Manager::launched(unit, &words, root, &mut read_over);
    let mut manager = launched.unwrap_or_else(|(_, refused)| panic!("{refused}"));
    assert_eq!(
        manager.timeout.is_some(),
        matches!(launch, Launch::Finite),
        "{launch:?}: the stand-in's stop timeout"
    );
    let held = |manager: &mut Manager| owner_told(&manager.said.text).is_some();
    manager.awaited(held, "the owner reaches its hand-back");
    let custody = (Some(boot), false);
    let dir = std::fs::File::open(state).unwrap();
    let mut clock = hasty();
    let stopped = match by {
        By::Start => {
            let serial = admitted.serial();
            let release = |limit| {
                released(
                    &binder,
                    serial,
                    Some(&admitted),
                    (&mut clock, limit),
                    base.limit_s,
                )
                .0
            };
            unwound(
                Ok(Unit::Own),
                (&mut manager, &base, 1),
                &mut clock_us,
                release,
            )
        }
        By::Stop => {
            let release = |serial: &str, limit| {
                released(&binder, serial, None, (&mut clock, limit), base.limit_s)
            };
            let exit = stop_run(
                &base,
                &dir,
                &mut manager,
                &mut clock_us,
                || Ok(release),
                custody,
            );
            Err(format!("stop exits {exit}"))
        }
    };
    assert!(
        bound.record() == record,
        "{by:?}: the release removed the record"
    );
    assert_eq!(
        bound.overrides(),
        unrestored,
        "{by:?}: no device is restored"
    );
    assert!(!manager.killed, "{by:?}: the final kill ended the owner");
    assert!(manager.running(), "{by:?}: the owner ended");
    let second = OwnerLock::acquire(state).map(drop);
    let second = second.map_err(|error| error.kind());
    let held = Err(std::io::ErrorKind::WouldBlock);
    assert_eq!(second, held, "{by:?}: the owner holds its lock");
    assert!(!custody_held(state, boot), "{by:?}: the mark is unwritten");
    let stopped = stopped.unwrap_err();
    match by {
        By::Start => {
            assert!(stopped.contains("unfinished at the limit"), "{stopped}");
            let kept = "start releases nothing while the unit";
            assert!(stopped.contains(kept), "{stopped}");
        }
        By::Stop => assert_eq!(stopped, "stop exits 1"),
    }
    drop(manager.main.stdin.take());
    manager.awaited(
        |manager| !manager.running(),
        "the owner ends behind its mark",
    );
    let ended = manager.main.wait().unwrap();
    assert!(ended.success(), "{by:?}: {ended}");
    assert!(custody_held(state, boot), "{by:?}: the mark stands");
    drop(locked(state));
    let mut clock = hasty();
    let release =
        |serial: &str, limit| released(&binder, serial, None, (&mut clock, limit), base.limit_s);
    let exit = stop_run(
        &base,
        &dir,
        &mut manager,
        &mut clock_us,
        || Ok(release),
        custody,
    );
    assert_eq!(exit, 1, "{by:?}: stop behind the mark");
    assert!(
        bound.record() == record,
        "{by:?}: the mark keeps the record"
    );
    assert_eq!(
        bound.overrides(),
        unrestored,
        "{by:?}: the mark keeps the device"
    );
}

#[test]
fn an_owner_held_behind_an_unwritten_mark_outlives_a_failed_start_s_unwind_and_keeps_its_device() {
    match std::env::var_os(ROOT) {
        Some(root) => owner_held(Path::new(&root)),
        None => held_through_a_stop_of_its_unit(By::Start, Launch::Own),
    }
}

#[test]
fn an_owner_held_behind_an_unwritten_mark_outlives_the_stop_command_and_keeps_its_device() {
    held_through_a_stop_of_its_unit(By::Stop, Launch::Own);
}

/// Under a stop timeout the service manager kills the owner at that timeout unless the owner's asks move it. The
/// launch's own words state no timeout, so under them no ask moves anything and a held owner outlives the stop
/// with or without its asks. Here the launch states half the case's limit: the owner outlives the stop command,
/// unkilled, by its asks alone.
#[test]
fn an_owner_held_behind_an_unwritten_mark_outlives_a_finite_stop_timeout_by_its_asks_alone() {
    held_through_a_stop_of_its_unit(By::Stop, Launch::Finite);
}

const TOOK: &str = "TOOK-THE-STOP-SIGNAL";
const STOPPING: &str = "KESTRIKE_CELL_CASE_STOP_AT_ITS_LIMIT";
const UNENDED_BY_STOP: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::extend_tests::",
    "a_stop_at_its_limit_leaves_a_live_owner_unkilled_and_unreleased_and_says_so",
);
const UNENDED_BY_START: &str = concat!(
    "storage::device::spdk::hardware_tests::cell::extend_tests::",
    "a_failed_start_s_stop_at_its_limit_leaves_a_live_owner_unkilled_and_unreleased_and_says_so",
);

static STOP_SIGNALS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

extern "C" fn stop_signal_counted(_: libc::c_int) {
    STOP_SIGNALS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// The stand-in owner of a stop at its limit. It counts each SIGTERM and does not end at one, asks the service
/// manager for no time and takes no lock. It ends once its input closes, and then tells the count.
fn owner_unended() {
    use std::io::{Read, Write};
    let counted = stop_signal_counted as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler makes one atomic add, which is async-signal-safe, and `signal` changes the disposition
    // of SIGTERM alone.
    let installed = unsafe { libc::signal(libc::SIGTERM, counted) };
    assert_ne!(installed, libc::SIG_ERR, "the stand-in counts SIGTERM");
    let mut out = std::io::stdout().lock();
    writeln!(out, "\n{HELD} {}", std::process::id())
        .and_then(|()| out.flush())
        .unwrap();
    loop {
        match std::io::stdin().read(&mut [0u8; 1]) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            _ => break,
        }
    }
    let took = STOP_SIGNALS.load(std::sync::atomic::Ordering::SeqCst);
    writeln!(out, "\n{TOOK} {took}")
        .and_then(|()| out.flush())
        .unwrap();
}

/// What a stop of the stand-in owner's unit left, read behind the command's return and the stand-in's own end.
struct Unended {
    /// The exit of `stop`, or the refusal of a failed start's unwind.
    outcome: Result<i32, String>,
    /// How long the command took.
    took: Duration,
    /// The calls of the release.
    released: u32,
    /// The stop requests that reached the manager.
    stops: u32,
    /// The count of SIGTERM that the stand-in told at its end.
    signals: Option<u32>,
}

/// `unended_through_a_stop_of_its_unit` launches the stand-in owner under the launch's own words, stops its unit
/// by `by` with a release that counts its calls and frees nothing, and holds what the stop must leave: the same
/// process alive behind the command, no kill by the manager, and a free owner lock, so that no lock held the
/// release back. It then closes the stand-in's input and holds that the stand-in ends with status 0, which no
/// signal's end gives.
fn unended_through_a_stop_of_its_unit(by: By, case: &str) -> Unended {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let (bound, base) = started_on_record();
    let (state, boot) = (bound.state.as_path(), bound.mappings.pair().1);
    let unit = unit_name(&base, 1);
    let lane = (case, super::subcommands::Started::Case);
    let words = cased_words(&unit, (&[], &[]), "/opt/kestrike-test", lane).unwrap();
    let root = state.parent().unwrap();
    let launched = Manager::launched_as(case, unit, &words, root, &mut read_over);
    let mut manager = launched.unwrap_or_else(|(_, refused)| panic!("{refused}"));
    let ready = |manager: &mut Manager| owner_told(&manager.said.text).is_some();
    manager.awaited(ready, "the stand-in owner counts the stop signal");
    let owner = owner_told(&manager.said.text);
    let released = std::cell::Cell::new(0_u32);
    let began = Instant::now();
    let outcome = match by {
        By::Start => {
            let release = |_| {
                released.set(released.get() + 1);
                true
            };
            let unwound = unwound(
                Ok(Unit::Own),
                (&mut manager, &base, 1),
                &mut clock_us,
                release,
            );
            unwound.map(|()| 0)
        }
        By::Stop => {
            let dir = std::fs::File::open(state).unwrap();
            let release = |_: &str, _: u64| {
                released.set(released.get() + 1);
                (true, None)
            };
            let custody = (Some(boot), false);
            Ok(stop_run(
                &base,
                &dir,
                &mut manager,
                &mut clock_us,
                || Ok(release),
                custody,
            ))
        }
    };
    let took = began.elapsed();
    assert!(!manager.killed, "{by:?}: the manager killed the owner");
    assert!(manager.running(), "{by:?}: the owner ended");
    assert_eq!(
        Some(manager.main.id()),
        owner,
        "{by:?}: the process that runs is the one that was launched"
    );
    let free = OwnerLock::acquire(state).map(drop);
    let free = free.map_err(|error| error.kind());
    assert_eq!(free, Ok(()), "{by:?}: no owner lock held the release back");
    drop(manager.main.stdin.take());
    manager.awaited(
        |manager| !manager.running(),
        "the stand-in ends once its input closes",
    );
    let ended = manager.main.wait().unwrap();
    assert!(ended.success(), "{by:?}: a signal ended the owner: {ended}");
    manager.awaited(|manager| manager.said.ended, "the stand-in's last line");
    let said = String::from_utf8_lossy(&manager.said.text).into_owned();
    let signals = said
        .split_once(TOOK)
        .and_then(|(_, told)| told.split_whitespace().next()?.parse().ok());
    Unended {
        outcome,
        took,
        released: released.get(),
        stops: manager.stops,
        signals,
    }
}

/// A stop that reaches its limit over an owner that takes the stop signal and does not end exits 1 once that
/// limit has passed, and ahead of a second one. It asks the manager once, the manager sends the one stop signal
/// and no kill, and the release is not
/// called though the owner lock is free. The line of the command names the unit and says that the owner did not
/// end, that stop sent it no kill and that it released nothing.
///
/// The case runs three ways: as the stand-in owner where `ROOT` is set, as the stop itself where `STOPPING` is
/// set, and else as the reader of that stop's error stream.
#[test]
fn a_stop_at_its_limit_leaves_a_live_owner_unkilled_and_unreleased_and_says_so() {
    if std::env::var_os(ROOT).is_some() {
        return owner_unended();
    }
    let limit = Duration::from_secs(LIMIT_S);
    if std::env::var_os(STOPPING).is_some() {
        let left = unended_through_a_stop_of_its_unit(By::Stop, UNENDED_BY_STOP);
        assert_eq!(left.outcome, Ok(1), "stop's exit");
        assert_eq!(left.released, 0, "stop called the release");
        assert_eq!(left.stops, 1, "stop asked the manager once");
        assert_eq!(
            left.signals,
            Some(1),
            "the stop signal reached the owner once"
        );
        let inside = limit <= left.took && left.took < limit * 2;
        assert!(inside, "stop returns at its limit: {:?}", left.took);
        return;
    }
    let scratch = state_scratch();
    let said = scratch.path().join("stderr");
    let mut child = super::tools_tests::launcher(UNENDED_BY_STOP, &said);
    child.env(STOPPING, "1").env_remove("RUST_TEST_NOCAPTURE");
    let ran = super::commands_tests::ran_as_a_child(UNENDED_BY_STOP, child, true, clock_us);
    let said = super::tools_tests::error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    assert!(status.success(), "{status:?}\n{printed}\n{said}");
    let line = "cell: the owner of the unit made-run-1-4-1 did not end inside stop's limit \
                (systemctl stop made-run-1-4-1: systemctl: unfinished at the limit): stop sent it no kill, \
                asked no second stop and released nothing\n";
    assert!(said.contains(line), "{said}");
}

/// The unwind of a failed start that stops its own unit says the same over that owner, and releases nothing.
#[test]
fn a_failed_start_s_stop_at_its_limit_leaves_a_live_owner_unkilled_and_unreleased_and_says_so() {
    if std::env::var_os(ROOT).is_some() {
        return owner_unended();
    }
    let limit = Duration::from_secs(LIMIT_S);
    let left = unended_through_a_stop_of_its_unit(By::Start, UNENDED_BY_START);
    let words = "the owner of the unit made-run-1-4-1 did not end inside the limit of start's stop \
                 (systemctl stop made-run-1-4-1: systemctl: unfinished at the limit): start sent it no kill \
                 and asked no second stop: start releases nothing while the unit made-run-1-4-1 may run";
    assert_eq!(left.outcome, Err(words.to_owned()));
    assert_eq!(left.released, 0, "the unwind called the release");
    assert_eq!(left.stops, 1, "the unwind asked the manager once");
    assert_eq!(
        left.signals,
        Some(1),
        "the stop signal reached the owner once"
    );
    let inside = limit <= left.took && left.took < limit * 2;
    assert!(inside, "the unwind returns at its limit: {:?}", left.took);
}

const ENDED: &str = "KESTRIKE_CELL_CASE_ENDED_OWNER_ROOT";
const OVER: &str = "the case fails over its ended owner";

#[test]
fn a_case_that_fails_over_its_owner_tells_what_the_owner_wrote_to_its_error_stream() {
    const NAME: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::extend_tests::",
        "a_case_that_fails_over_its_owner_tells_what_the_owner_wrote_to_its_error_stream",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    if let Some(root) = std::env::var_os(ENDED) {
        let words = cased_words(
            "unit",
            (&[], &[]),
            "/opt/kestrike-test",
            (CASE, super::subcommands::Started::Case),
        )
        .unwrap();
        let launched =
            Manager::launched("unit".to_owned(), &words, Path::new(&root), &mut read_over);
        let mut manager = launched.unwrap_or_else(|(_, refused)| panic!("{refused}"));
        manager.awaited(|manager| !manager.running(), "the owner ends");
        panic!("{OVER}");
    }
    let scratch = state_scratch();
    let said = scratch.path().join("stderr");
    let mut child = super::tools_tests::launcher(NAME, &said);
    child
        .env(ENDED, scratch.path())
        .env_remove("RUST_TEST_NOCAPTURE");
    let ran = super::commands_tests::ran_as_a_child(NAME, child, true, clock_us);
    let said = super::tools_tests::error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let failed = status.code() == Some(101) && printed.contains(OVER);
    assert!(failed, "premise: {status:?}\n{printed}\n{said}");
    let owner_s = said.contains(CASE) && said.contains("panicked at ");
    assert!(owner_s, "{said:?}\n{printed}");
}

#[test]
fn a_refused_reader_of_the_owner_s_error_stream_kills_and_reaps_the_owner() {
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let (bound, base) = started_on_record();
    let unit = unit_name(&base, 1);
    let words = cased_words(
        &unit,
        (&[], &[]),
        "/opt/kestrike-test",
        (CASE, super::subcommands::Started::Case),
    )
    .unwrap();
    let root = bound.state.parent().unwrap();
    let mut readers = 0;
    let seen = std::cell::Cell::new(None);
    let mut refusing = |pipe: Box<dyn std::io::Read + Send>| {
        readers += 1;
        if readers > 1 {
            return Err(std::io::ErrorKind::OutOfMemory.into());
        }
        let held = held_over(pipe)?;
        seen.set(owner_told(&held.text).map(probed));
        Ok(held)
    };
    let launched = Manager::launched(unit, &words, root, &mut refusing);
    let Err((mut owner, refused)) = launched else {
        panic!("a manager stands behind its second reader's refusal");
    };
    assert_eq!(readers, 2, "the second reader is refused");
    assert_eq!(refused, "the owner's reader: OutOfMemory");
    assert!(
        owner.1,
        "the launch ends the owner through `Owner::ended`, which sets the returned owner's flag"
    );
    let running = Some((0, None));
    assert_eq!(
        seen.get(),
        running,
        "premise: the probe sees the owner while it holds"
    );
    assert_eq!(
        probed(owner.id()),
        (-1, Some(libc::ECHILD)),
        "the owner is reaped"
    );
    let ended = owner.try_wait().unwrap().and_then(|status| status.signal());
    assert_eq!(
        ended,
        Some(libc::SIGKILL),
        "the owner holds while its input stays open, so the manager's kill ends it"
    );
}

const FAILED_PREMISE: &str = "premise: the reader's own check fails";

#[test]
fn the_hold_reader_returns_a_failed_read_of_the_owner_s_output_with_its_kind() {
    struct Refusing;
    impl std::io::Read for Refusing {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
    }
    let read = held_over(Box::new(Refusing)).map(drop);
    let refused = Err(std::io::ErrorKind::PermissionDenied);
    assert_eq!(read.map_err(|error| error.kind()), refused);
}

#[test]
fn a_reader_that_panics_inside_the_launch_leaves_the_owner_killed_and_reaped() {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let (bound, base) = started_on_record();
    let (state, boot) = (bound.state.as_path(), bound.mappings.pair().1);
    let unit = unit_name(&base, 1);
    let words = cased_words(
        &unit,
        (&[], &[]),
        "/opt/kestrike-test",
        (CASE, super::subcommands::Started::Case),
    )
    .unwrap();
    let root = state.parent().unwrap();
    let told = std::cell::Cell::new(None);
    let seen = std::cell::Cell::new(None);
    let mut failing = |pipe: Box<dyn std::io::Read + Send>| -> std::io::Result<Listing> {
        told.set(owner_told(&held_over(pipe)?.text));
        seen.set(told.get().map(probed));
        panic!("{FAILED_PREMISE}");
    };
    let launched = || Manager::launched(unit, &words, root, &mut failing).map(drop);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(launched));
    let unwound = unwound.map(|launched| launched.map_err(|(_, refused)| refused));
    let line = unwound.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text));
    let failed = Err(Some(FAILED_PREMISE.to_owned()));
    assert_eq!(line, failed, "the reader's panic leaves the launch");
    let owner = told.get().expect("the owner tells its process ID");
    let running = Some((0, None));
    assert_eq!(
        seen.get(),
        running,
        "premise: the probe sees the owner while it holds"
    );
    assert_eq!(
        probed(owner),
        (-1, Some(libc::ECHILD)),
        "the owner is reaped"
    );
    assert!(
        !custody_held(state, boot),
        "the owner writes its mark once its input closes, so a kill ahead of that close ended it"
    );
    let free = OwnerLock::acquire(state).map(drop);
    assert_eq!(
        free.map_err(|error| error.kind()),
        Ok(()),
        "the owner's lock"
    );
}

#[test]
fn an_owner_s_end_bounds_each_wait_and_waits_once_more_behind_a_refused_kill_or_a_live_child() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    type Reading = std::io::Result<Option<ExitStatus>>;
    type Row = (Option<i32>, Vec<Reading>, &'static [&'static str], String);
    let running = || -> Reading { Ok(None) };
    let exited = || -> Reading { Ok(Some(ExitStatus::from_raw(0))) };
    let unreached = "the owner's end; no kill reached it (PermissionDenied): it still runs";
    let unwaited = "the owner's end; it still runs behind its kill";
    let twice: &[&str] = &["kill", "try_wait", "close", "try_wait"];
    let rows: [Row; 5] = [
        (
            None,
            vec![exited()],
            &["kill", "try_wait", "close"],
            String::new(),
        ),
        (
            None,
            vec![running(), exited()],
            twice,
            format!("{unwaited}; it exited once its input closed"),
        ),
        (
            None,
            vec![running(), running()],
            twice,
            format!("{unwaited}; unreaped behind its closed input"),
        ),
        (
            Some(libc::EPERM),
            vec![running(), exited()],
            twice,
            format!("{unreached}; it exited once its input closed"),
        ),
        (
            Some(libc::EPERM),
            vec![running(), running()],
            twice,
            format!("{unreached}; unreaped behind its closed input"),
        ),
    ];
    for (refused, readings, calls, left) in rows {
        let trace = std::cell::RefCell::new(Vec::new());
        let mut child = super::tools_tests::Scripted::new(readings);
        child.refused = refused;
        let mut child = super::tools_tests::Traced(child, &trace);
        let close = || trace.borrow_mut().push("close");
        let ended = ended_over(&mut child, close, Duration::ZERO);
        assert_eq!(ended, left, "a kill refused with {refused:?}");
        assert_eq!(trace.into_inner(), calls, "the calls behind {left:?}");
    }
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let trace = std::cell::RefCell::new(Vec::new());
    let child = super::tools_tests::Scripted::new(vec![running(), running()]);
    let mut child = super::tools_tests::Traced(child, &trace);
    let left = ended_over(
        &mut child,
        || trace.borrow_mut().push("close"),
        Duration::ZERO,
    );
    let unreaped = "the owner's reader: PermissionDenied; the owner's end; it still runs behind its kill; unreaped behind its closed input";
    assert_eq!(
        refusal(&denied, &left),
        unreaped,
        "a refused reader over an owner that stays unreaped"
    );
    let reaped = "the owner's reader: PermissionDenied";
    assert_eq!(
        refusal(&denied, ""),
        reaped,
        "a refused reader over a reaped owner"
    );
}
