//! Each stand-in writer case runs in a restarted test executable.

mod cases {
    use std::fs::{self, File};
    use std::io::{self, Read, Write};
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use super::super::beside::{Gate, WAITS_AT_ITS_OPEN, install_beside_with};
    use super::super::{Holder, Start, bounded, install_beside, started_again};
    use crate::process_support::{Pinned, Stat, report};
    use crate::stand_in::{
        LIMIT, executable, install, install_with, install_with_output, waitable,
    };

    /// The cases identify a run of the stand-in by its exit code 7.
    const TEXT: &str = "#!/bin/sh\nexit 7\n";

    /// The longest run of a case's restarted test executable.
    const RESTART: Duration = Duration::from_secs(300);

    fn start(file: &Path) -> io::Result<ExitStatus> {
        Command::new(file)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }

    fn shown(started: io::Result<ExitStatus>) -> Result<Option<i32>, Option<i32>> {
        started
            .map(|status| status.code())
            .map_err(|error| error.raw_os_error())
    }

    fn refusal(ended: std::thread::Result<()>) -> String {
        let payload = ended.expect_err("the writer panics");
        let message = payload.downcast_ref::<String>();
        message
            .expect("the panic carries a formatted message")
            .clone()
    }

    fn absent(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .map_err(|error| error.kind())
            .err()
            == Some(io::ErrorKind::NotFound)
    }

    fn written(path: &Path) {
        let found = fs::symlink_metadata(path).expect("the file stands");
        assert!(found.is_file(), "{}", path.display());
        assert_eq!(found.permissions().mode() & 0o7777, 0o755);
        assert_eq!(fs::read_to_string(path).expect("the file reads"), TEXT);
    }

    /// The start directory's name identifies `arm` to the restarted process.
    fn restarted(case: &str, variable: &str, arm: &str, options: &[&str]) {
        let mut command = Command::new("/usr/bin/env");
        command
            .args(options)
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
        let start = Start::named(&mut command, variable, arm);
        let limit = if case == DIAGNOSTIC {
            Duration::from_secs(30)
        } else {
            RESTART
        };
        let output = bounded(command, limit);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{arm}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(start.taken(), "{shown}");
    }

    fn arm(place: &Path) -> &str {
        let name = place.file_name().and_then(std::ffi::OsStr::to_str);
        name.expect("the directory is named by the arm")
    }

    fn window(place: &Path) {
        let here = place.join("written-here");
        let mut file = File::create(&here).expect("the file opens");
        file.write_all(TEXT.as_bytes())
            .expect("the text is written");
        let holder = Holder::forked();
        drop(file);
        fs::set_permissions(&here, fs::Permissions::from_mode(0o755))
            .expect("the file is made executable");
        let busy = shown(start(&here));
        holder.released();
        assert_ne!(
            busy,
            Ok(Some(7)),
            "this kernel starts a file that is held open for writing, so the case cannot show \
             the window"
        );
        assert_eq!(busy, Err(Some(libc::ETXTBSY)));
        assert_eq!(
            shown(start(&here)),
            Ok(Some(7)),
            "the same file starts once the holder has ended"
        );

        let by_child = place.join("written-by-the-child");
        let mut holder = None;
        install_beside(&by_child, TEXT.as_bytes(), 0o755, || {
            holder = Some(Holder::forked())
        })
        .expect("the writer installs the fixture");
        written(&by_child);
        let free = shown(start(&by_child));
        holder.expect("the holder is forked").released();
        assert_eq!(free, Ok(Some(7)));
    }

    const WINDOW: &str = "restart::writer::cases::a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote";
    const WINDOW_AT: &str = "KESTRIKE_TOOLS_WRITER_WINDOW";

    #[test]
    fn a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote() {
        match started_again(WINDOW_AT) {
            Some(place) => window(&place),
            None => restarted(WINDOW, WINDOW_AT, "window", &[]),
        }
    }

    fn unstepped() {
        panic!("a step ran beside a writer that stood away from its open");
    }

    fn away(place: &Path) {
        assert_eq!(
            WAITS_AT_ITS_OPEN,
            "set -C; umask 077; exec 3<&1 > executable; read go <&3 || exit 1; exec /bin/cat 3<&-",
            "the writer's words were read against bash and dash, and so is a change of them"
        );
        let file = place.join("stand-in");
        let refused = |script: &str, limit: Duration| {
            let refused = install_beside_with(&file, b"", 0o755, script, limit, unstepped);
            let error = refused.expect_err("the writer stands away from its open");
            assert!(childless(), "{script}: the refused writer is reaped");
            assert!(
                absent(&file),
                "{script}: the refused writer published no file"
            );
            assert_eq!(fs::read_dir(place).unwrap().count(), 0, "{script}");
            error
        };
        let ended = refused("exit 7", LIMIT);
        let exited = libc::CLD_EXITED;
        assert_eq!(
            ended.to_string(),
            format!("the writer ended ahead of its wait: code {exited}, status 7")
        );
        let (killed, signal) = (libc::CLD_KILLED, libc::SIGKILL);
        assert_eq!(
            refused("kill -KILL $$", LIMIT).to_string(),
            format!("the writer ended ahead of its wait: code {killed}, status {signal}")
        );
        let elsewhere = "the waiting writer's standard output is ";
        let rows = [
            ("exec 3<&1 > /dev/null; read go <&3", "/dev/null"),
            ("exec 3<&1 >> input; read go <&3", "/input"),
            (
                ": > executable; exec 3<&1 1< executable; read go <&3",
                "/executable",
            ),
        ];
        for (script, output) in rows {
            let text = refused(script, LIMIT).to_string();
            let named = text.strip_prefix(elsewhere).and_then(|rest| {
                let (path, flags) = rest.split_once(" with the flags ")?;
                path.ends_with(output).then_some(flags)
            });
            let flags = named.unwrap_or_else(|| panic!("{script}: {text}"));
            assert!(flags.starts_with("Some("), "{script}: {text}");
        }
        let limit = Duration::from_millis(300);
        let began = Instant::now();
        let late = refused("exec /bin/sleep 30", limit);
        let took = began.elapsed();
        assert!(took >= limit && took < LIMIT, "{took:?}");
        assert_eq!(late.kind(), io::ErrorKind::TimedOut, "{late}");
        assert_eq!(late.to_string(), "the writer ran 300ms without its wait");
        let stopped = refused("exec > executable; kill -STOP $$", limit);
        assert_eq!(stopped.to_string(), late.to_string());
        let first = Instant::now();
        let readings = [Duration::ZERO, limit, limit + Duration::from_nanos(1)];
        let mut read = 0;
        let gate = Gate::new().expect("the gate is made");
        let scripted = install_with(&file, b"", 0o755, "exec /bin/sleep 30", LIMIT, |child| {
            gate.holds(child, limit, || {
                let past = readings.get(read).copied();
                read += 1;
                first + past.unwrap_or(Duration::from_secs(3600))
            })
        })
        .expect_err("a writer that runs on is refused on the scripted clock");
        assert_eq!(
            read, 3,
            "a reading at the limit waits, and the first reading past the limit refuses"
        );
        assert_eq!(scripted.kind(), io::ErrorKind::TimedOut, "{scripted}");
        assert_eq!(scripted.to_string(), late.to_string());
        assert!(
            childless(),
            "the writer refused on the scripted clock is reaped"
        );
        assert!(absent(&file), "that writer published no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        // The kernel refuses a reader that is not root the descriptors of a process that has
        // given up its memory and is not reaped. The read of the writer's standard input here
        // kills the writer, waits for the report of its end and answers as the kernel does
        // then, so the look behind that read names the end.
        for refusal in [libc::EACCES, libc::ESRCH] {
            let mut looks = 0;
            let ending = install_with(&file, b"", 0o755, "exec /bin/sleep 30", LIMIT, |child| {
                Gate::new()?.holds_by(child, LIMIT, Instant::now, |id| {
                    looks += 1;
                    let writer = rustix::process::Pid::from_child(child);
                    rustix::process::kill_process(writer, rustix::process::Signal::KILL)?;
                    let begun = Instant::now();
                    while report(id, libc::WEXITED | libc::WNOWAIT)?.is_none() {
                        assert!(begun.elapsed() < LIMIT, "the killed writer ends");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(io::Error::from_raw_os_error(refusal))
                })
            })
            .expect_err("a writer that ends behind a refused look is refused");
            assert_eq!(looks, 1, "the report behind the refused look ends the wait");
            assert_eq!(
                ending.to_string(),
                format!("the writer ended ahead of its wait: code {killed}, status {signal}"),
                "errno {refusal}"
            );
            assert!(childless(), "the writer that ended is reaped");
            assert!(absent(&file), "that writer published no file");
            assert_eq!(fs::read_dir(place).unwrap().count(), 0);
        }
        // A writer whose standard input is refused at every look is refused at the limit, and
        // the error names the refusal.
        let denied = || io::Error::from_raw_os_error(libc::EACCES);
        let mut read = 0;
        let unread = install_with(&file, b"", 0o755, "exec /bin/sleep 30", LIMIT, |child| {
            let clock = || {
                let past = readings.get(read).copied();
                read += 1;
                first + past.unwrap_or(Duration::from_secs(3600))
            };
            Gate::new()?.holds_by(child, limit, clock, |_| Err(denied()))
        })
        .expect_err("a writer whose standard input is refused for good is refused");
        assert_eq!(read, 3, "a refused look waits as a look away from the gate");
        assert_eq!(unread.kind(), io::ErrorKind::TimedOut, "{unread}");
        assert_eq!(
            unread.to_string(),
            format!(
                "the writer ran 300ms without its wait, its standard input refused: {}",
                denied()
            )
        );
        assert!(childless(), "the writer refused at the limit is reaped");
        assert!(absent(&file), "that writer published no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        // The writer waits at a FIFO behind its open of the staged file. The clock's second
        // reading lets the writer go, waits until procfs names one pipe as the writer's standard
        // input and as its descriptor 3, and passes the limit, so the look behind that reading
        // finds the writer at the gate.
        let release = fifo(place);
        let gate = Gate::new().expect("the gate is made");
        let output = gate.output().expect("the gate's reading end is copied");
        let waits = format!(
            "set -C; umask 077; exec 3<&1 > executable; : < {}; read go <&3 || exit 1; \
             exec /bin/cat 3<&-",
            super::super::shell_word(&release)
        );
        let mut read = 0;
        install_with_output(
            &file,
            TEXT.as_bytes(),
            0o755,
            &waits,
            output,
            LIMIT,
            |child| {
                let at = |descriptor: u32| {
                    fs::read_link(format!("/proc/{}/fd/{descriptor}", child.id()))
                };
                gate.holds(child, limit, || {
                    read += 1;
                    if read < 2 {
                        return first;
                    }
                    if read == 2 {
                        let go = File::options().write(true).open(&release);
                        drop(go.expect("the writer holds the FIFO's other end"));
                        let begun = Instant::now();
                        while !matches!((at(0), at(3)), (Ok(input), Ok(moved)) if input == moved) {
                            assert!(begun.elapsed() < LIMIT, "the writer reaches the gate");
                            std::thread::sleep(Duration::from_millis(2));
                        }
                    }
                    first + limit + Duration::from_nanos(1)
                })?;
                gate.released()
            },
        )
        .expect("a writer that reaches the gate inside the reading past the limit is found there");
        assert_eq!(
            read, 2,
            "the look behind the reading past the limit ends the wait"
        );
        written(&file);
        fs::remove_file(&file).unwrap();
        fs::remove_file(&release).unwrap();
        assert!(childless());
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let copies = "set -C; umask 077; exec /bin/cat > executable";
        let copied = format!("the writer ended ahead of its wait: code {exited}, status 0");
        assert_eq!(refused(copies, LIMIT).to_string(), copied);
        let kept = place.join("kept");
        fs::write(&kept, b"kept").unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o640)).unwrap();
        let before = fs::metadata(&kept).unwrap();
        let over = install_beside_with(&kept, TEXT.as_bytes(), 0o755, copies, LIMIT, unstepped);
        assert_eq!(
            over.expect_err("the writer never waits").to_string(),
            copied
        );
        let after = fs::metadata(&kept).unwrap();
        assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
        assert_eq!(fs::read(&kept).unwrap(), b"kept");
        fs::remove_file(&kept).unwrap();
        assert!(childless(), "the writer over a kept file is reaped");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut reaped = None;
        let lost = install_with(&file, b"", 0o755, "exit 0", LIMIT, |child| {
            let writer = rustix::process::Pid::from_child(child);
            let waited = rustix::io::retry_on_intr(|| {
                rustix::process::waitpid(Some(writer), rustix::process::WaitOptions::empty())
            });
            reaped = Some(waited.is_ok_and(|ended| ended.is_some()));
            Gate::new()?.holds(child, LIMIT, Instant::now)
        })
        .expect_err("the look at a reaped writer fails");
        assert_eq!(
            reaped,
            Some(true),
            "the case reaped the writer ahead of the look"
        );
        assert_eq!(lost.raw_os_error(), Some(libc::ECHILD), "{lost}");
        assert!(childless());
        assert!(absent(&file), "a lost writer publishes no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut left = None;
        let exits = install_with(&file, b"", 0o755, "exit 7", LIMIT, |child| {
            let refused = Gate::new()?.holds(child, LIMIT, Instant::now);
            let look = report(child.id(), libc::WEXITED | libc::WNOWAIT);
            left = Some(look.map_err(|error| error.raw_os_error()));
            refused
        })
        .expect_err("a writer that exits is refused");
        assert_eq!(
            left,
            Some(Ok(Some((exited, 7)))),
            "the look keeps the exit waitable"
        );
        assert_eq!(exits.to_string(), ended.to_string());
        assert!(childless());
        assert!(absent(&file), "a writer that exits publishes no file");
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        let mut other = Command::new("/bin/sh")
            .args(["-c", "exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("another child starts");
        let exit = libc::WEXITED | libc::WNOWAIT;
        let began = Instant::now();
        let mut look = report(other.id(), exit);
        while matches!(look, Ok(None)) && began.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(2));
            look = report(other.id(), exit);
        }
        if !matches!(look, Ok(Some((libc::CLD_EXITED, 3)))) {
            let killed = other.kill();
            let reaped = shown(other.wait());
            panic!("another child exits 3: {look:?}; kill {killed:?}, reap {reaped:?}");
        }
        let installed = install_beside(&file, TEXT.as_bytes(), 0o755, || {});
        let ended = shown(other.wait());
        installed.expect("the look reads its own writer beside another child's exit");
        assert_eq!(ended, Ok(Some(3)), "the other child's exit stays waitable");
        written(&file);
        fs::remove_file(&file).unwrap();
        assert!(childless());
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);
    }

    const AWAY: &str = "restart::writer::cases::a_writer_that_ends_runs_on_or_stops_away_from_its_open_is_refused_with_no_step_beside_it";
    const AWAY_AT: &str = "KESTRIKE_TOOLS_WRITER_AWAY";

    /// `install_beside` runs its step only beside a writer that waits at the gate with the staged
    /// file as its standard output, open for writing. A writer that exits, one that waits at the
    /// gate on the null device, on another file or on the staged file open for reading, and one
    /// that runs past the limit or stops itself ahead of the gate each cause
    /// `install_beside_with` to return an error identifying the failed condition.
    /// On a scripted clock, a reading at the limit keeps `Gate::holds` waiting and the next
    /// reading, one nanosecond past the limit, ends it with `TimedOut`.
    /// A writer that ends behind a look whose read of its standard input the kernel refuses is
    /// named by its end, and one whose every such read is refused is refused at the limit, with
    /// the refusal in the error.
    /// A writer that reaches the gate inside the reading that passes the limit is found by the
    /// look behind that reading, and its file is installed.
    /// A writer waiting at its open installs the file even when another child's exit is pending,
    /// and that exit stays waitable.
    #[test]
    fn a_writer_that_ends_runs_on_or_stops_away_from_its_open_is_refused_with_no_step_beside_it() {
        match started_again(AWAY_AT) {
            Some(place) => away(&place),
            None => restarted(AWAY, AWAY_AT, "away", &[]),
        }
    }

    /// A `waitid` for any child fails with `ECHILD` in a process that has no child, running or
    /// unreaped. `WNOWAIT` leaves a child it finds waitable.
    fn childless() -> bool {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer
        // to a local that lives across the call.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_ALL, 0, &mut info, options)
        };
        waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }

    fn reaped(place: &Path) {
        let file = place.join("stand-in");
        let ignored = crate::fis_support::window::ignores(libc::SIGCHLD);
        if arm(place) == "ignored" {
            assert!(ignored, "the window starts with SIGCHLD ignored");
            let message = refusal(std::panic::catch_unwind(|| executable(&file, TEXT)));
            let reason = "SIGCHLD is ignored, so the kernel reaps the child";
            assert_eq!(
                message,
                format!("{} is not written: {reason}", file.display())
            );
            assert!(childless(), "the refused writer started no child");
            assert!(absent(&file), "no child wrote");
            return;
        }
        assert!(!ignored, "the window starts with SIGCHLD at its default");
        assert_eq!(
            std::env::var("SHELLOPTS").as_deref(),
            Ok("noexec"),
            "the window carries a shell option under which a shell runs no command"
        );
        executable(&file, TEXT);
        written(&file);
        assert_eq!(shown(start(&file)), Ok(Some(7)));
        std::env::set_current_dir(place).expect("the working directory changes");
        executable(Path::new("--help"), TEXT);
        written(&place.join("--help"));
    }

    const REAPED: &str =
        "restart::writer::cases::a_stand_in_is_not_written_where_the_kernel_reaps_the_writer";
    const REAPED_AT: &str = "KESTRIKE_TOOLS_WRITER_REAPED";

    /// An ignored SIGCHLD makes the kernel reap the writer's child, so `executable` refuses ahead
    /// of spawning. The default SIGCHLD disposition provides the control.
    #[test]
    fn a_stand_in_is_not_written_where_the_kernel_reaps_the_writer() {
        match started_again(REAPED_AT) {
            Some(place) => reaped(&place),
            None => {
                restarted(REAPED, REAPED_AT, "ignored", &["--ignore-signal=CHLD"]);
                let options = ["--default-signal=CHLD", "SHELLOPTS=noexec"];
                restarted(REAPED, REAPED_AT, "default", &options);
            }
        }
    }

    fn refused(place: &Path) {
        let below = place.join("missing/stand-in");
        let error = install(&below, TEXT.as_bytes(), 0o755, |_| {
            panic!("unexpected child")
        })
        .expect_err("the parent directory is missing");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(absent(&place.join("missing")));
        let file = place.join("stand-in");
        let error = install_with(&file, b"", 0o755, "a\0b", LIMIT, |_| {
            panic!("unexpected child")
        })
        .expect_err("the writer command contains NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(childless());
        assert!(absent(&file));
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        fs::write(&file, b"kept").unwrap();
        let parent = File::open(place).unwrap();
        parent
            .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        let saved = getrlimit(Resource::Fsize);
        setrlimit(
            Resource::Fsize,
            Rlimit {
                current: Some(4),
                ..saved
            },
        )
        .unwrap();
        let too_large = install(&file, b"long!", 0o755, |_| panic!("unexpected child"));
        assert_eq!(too_large.unwrap_err().raw_os_error(), Some(libc::EFBIG));
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(
            parent.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH
        );
        install(&file, b"fits", 0o755, |_| {}).unwrap();
        setrlimit(Resource::Fsize, saved).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"fits");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const REFUSED: &str =
        "restart::writer::cases::a_write_that_fails_and_a_writer_that_cannot_start_are_named";
    const REFUSED_AT: &str = "KESTRIKE_TOOLS_WRITER_REFUSED";

    #[test]
    fn a_write_that_fails_and_a_writer_that_cannot_start_are_named() {
        match started_again(REFUSED_AT) {
            Some(place) => refused(&place),
            None => restarted(REFUSED, REFUSED_AT, "refused", &["--default-signal=XFSZ"]),
        }
    }

    fn fifo(place: &Path) -> std::path::PathBuf {
        let fifo = place.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        // The process's umask filters the mode `mkfifo` is given, so the owner's read and write
        // bits are set on the entry itself.
        fs::set_permissions(&fifo, fs::Permissions::from_mode(0o600))
            .expect("the FIFO's mode is set");
        fifo
    }

    /// The script exits with status 97 if the procfs read fails or 98 if the environment is
    /// nonempty. Otherwise, the script stops itself.
    const STOPS_WHEN_EMPTY: &str =
        "env=$(/bin/cat /proc/$$/environ) || exit 97; [ -z \"$env\" ] || exit 98; kill -STOP $$";

    fn limited(place: &Path) {
        super::super::own_proc();
        let file = place.join("stand-in");
        fs::write(&file, b"kept").unwrap();
        assert!(std::env::var_os(LIMITED_AT).is_some());
        let limit = Duration::from_millis(300);
        let error = install_with(
            &file,
            TEXT.as_bytes(),
            0o755,
            STOPS_WHEN_EMPTY,
            limit,
            |_| Ok(()),
        )
        .expect_err("the stopped writer needs to be killed");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(error.to_string().contains("unix_wait_status(9)"), "{error}");
        assert!(childless(), "the killed writer is reaped");
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const LIMITED: &str =
        "restart::writer::cases::a_writer_past_its_limit_is_killed_reaped_and_named";
    const LIMITED_AT: &str = "KESTRIKE_TOOLS_WRITER_LIMITED";

    #[test]
    fn a_writer_past_its_limit_is_killed_reaped_and_named() {
        match started_again(LIMITED_AT) {
            Some(place) => limited(&place),
            None => restarted(LIMITED, LIMITED_AT, "limited", &[]),
        }
    }

    const DIAGNOSTIC: &str = "restart::writer::cases::a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives";
    const DIAGNOSTIC_AT: &str = "KESTRIKE_TOOLS_WRITER_DIAGNOSTIC";

    #[test]
    fn a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives() {
        let Some(place) = started_again(DIAGNOSTIC_AT) else {
            return restarted(DIAGNOSTIC, DIAGNOSTIC_AT, "diagnostic", &[]);
        };
        let leaf = place.join("stand-in");
        let rows = [
            (
                "printf 'writer message:' >&2; exit 7",
                "writer message:".to_owned(),
            ),
            (
                "{ printf 'writer message:'; printf '%16384s' .; printf 'over the limit'; } >&2; exit 7",
                format!(
                    "writer message:{}",
                    " ".repeat(16 * 1024 - "writer message:".len())
                ),
            ),
        ];
        for (script, expected) in rows {
            let mut holder = None;
            let error = install_with(&leaf, b"", 0o755, script, LIMIT, |_| {
                holder = Some(Holder::forked());
                Ok(())
            })
            .expect_err("the writer exits with status 7");
            holder.expect("the inheriting fork ran").released();
            assert!(childless());
            assert_eq!(error.kind(), io::ErrorKind::Other);
            let text = error.to_string();
            let diagnostic = text
                .strip_prefix("writer ended with exit status: 7: ")
                .expect("the exit status is reported");
            assert_eq!(diagnostic, expected);
            assert_eq!(fs::read_dir(&place).unwrap().count(), 0);
        }
    }

    fn held(place: &Path) {
        let fifo = fifo(place);
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        install_with(
            &place.join("stand-in"),
            TEXT.as_bytes(),
            0o755,
            &script,
            LIMIT,
            |_| {
                File::create_new(place.join("started")).expect("the marker is made");
                Ok(())
            },
        )
        .expect("the writer returns");
    }

    fn runs(needle: &[u8]) -> bool {
        let entries = fs::read_dir("/proc").expect("procfs is mounted");
        entries.filter_map(Result::ok).any(|entry| {
            fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                let mut windows = cmdline.windows(needle.len());
                windows.any(|window| window == needle)
            })
        })
    }

    const HELD: &str =
        "restart::writer::cases::a_writer_held_at_its_open_ends_with_its_caller_s_process_group";
    const HELD_AT: &str = "KESTRIKE_TOOLS_WRITER_HELD";

    /// The caller's process group includes its writer, which a FIFO blocks. The writer's command
    /// line holds the FIFO's path, which shows the writer running before the kill of that group
    /// and gone after it.
    #[test]
    fn a_writer_held_at_its_open_ends_with_its_caller_s_process_group() {
        if let Some(place) = started_again(HELD_AT) {
            return held(&place);
        }
        waitable().expect("the caller can be waited for");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", HELD, "--nocapture", "--test-threads", "1"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Start::named(&mut command, HELD_AT, "held");
        let marker = start.place().join("started");
        let fifo = start.place().join("fifo");
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        let needle = [script.as_bytes(), b"\0"].concat();
        let mut caller = command.spawn().expect("the test executable starts");
        let begun = Instant::now();
        while !marker.exists() {
            let ended = caller.try_wait().expect("the caller is waited for");
            assert_eq!(ended, None, "the caller ended ahead of its writer's start");
            if begun.elapsed() > RESTART {
                let ended = (caller.kill(), caller.wait());
                panic!("the caller started no writer within {RESTART:?}: {ended:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let stood = runs(&needle);
        let group = -libc::pid_t::try_from(caller.id()).expect("a process id fits");
        // SAFETY: A negated leader PID directs `kill` to the process group. The group's leader
        // remains unreaped, since this thread is its one waiter and has reaped no child, so the
        // group is the caller's.
        let killed = unsafe { libc::kill(group, libc::SIGKILL) };
        let reaped = caller.wait().expect("the caller is reaped");
        assert!(
            stood,
            "the writer runs before the kill of its caller's group"
        );
        assert_eq!((killed, reaped.signal()), (0, Some(libc::SIGKILL)));
        let begun = Instant::now();
        while runs(&needle) {
            let waited = begun.elapsed();
            assert!(waited < Duration::from_secs(30), "the writer still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The installer of the three cases below. It installs through `install_beside`, and its step
    /// beside the waiting writer makes the marker `beside` and returns at the end of this
    /// process's standard input, which the case holds open. Ahead of the marker the step starts
    /// `/bin/cat` on that standard input in the arm `started`, and forks a holder in the arm
    /// `forked`.
    fn waits_beside(place: &Path) {
        let installed = install_beside(&place.join("stand-in"), TEXT.as_bytes(), 0o755, || {
            let mut started = (arm(place) == "started").then(|| {
                let mut other = Command::new("/bin/cat");
                other.stdout(Stdio::null()).stderr(Stdio::null());
                other.spawn().expect("the other program starts")
            });
            let forked = (arm(place) == "forked").then(Holder::forked);
            File::create_new(place.join("beside")).expect("the marker is made");
            let _the_case_closed_the_input = io::stdin().read(&mut [0]);
            drop(forked);
            if let Some(other) = &mut started {
                let _ = other.wait();
            }
        });
        installed.expect("the writer installs the file once the step returns");
    }

    /// The children of the process `parent` that `/proc` lists, each with its argument vector.
    fn children(parent: u32) -> Vec<(Stat, Vec<u8>)> {
        let parent = libc::pid_t::try_from(parent).expect("a process id fits");
        let listed = fs::read_dir("/proc").expect("procfs is mounted");
        let child = |entry: fs::DirEntry| {
            let stat = Stat::read(entry.file_name().to_str()?.parse().ok()?).ok()??;
            let argv = fs::read(format!("/proc/{}/cmdline", stat.pid)).ok()?;
            (stat.parent == parent).then_some((stat, argv))
        };
        listed.filter_map(Result::ok).filter_map(child).collect()
    }

    /// An installer that the case has not reaped. Its step returns once the case closes the
    /// installer's standard input, and the drop kills and reaps an installer that runs on
    /// [`LIMIT`] behind that.
    struct Installer(Child);

    impl Drop for Installer {
        fn drop(&mut self) {
            let begun = Instant::now();
            while matches!(self.0.try_wait(), Ok(None)) && begun.elapsed() < LIMIT {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = (self.0.kill(), self.0.wait());
        }
    }

    /// The longest span from the reaped end of a killed installer to its writer's end. The span
    /// holds no deadline: the kernel closes the gate's writing end with the installer, and the
    /// writer's read returns. A writer with no end of its own waits without end, so every bound
    /// stands below the wait of that failure, and this one stands above five times the slowest
    /// span that whole runs of the test target at 16 test threads showed.
    const ORPHAN: Duration = Duration::from_secs(20);

    const BESIDE_AT: &str = "KESTRIKE_TOOLS_WRITER_BESIDE";

    /// `ends_without_its_installer` starts `case` again as the installer of the arm `arm`, kills
    /// the installer alone once its step runs beside the waiting writer, and requires the
    /// writer's end within [`ORPHAN`]. The installer stays in this process's group: the kernel
    /// hangs up a group that its leader's end orphans with a stopped member, which would end a
    /// writer that had stopped itself. The case holds the writer, and the child the step started
    /// or forked, by a pidfd that kills it at the case's end. A program the step started still
    /// runs at the writer's end.
    ///
    /// In the arm `forked` the case stops the holder ahead of the kill, so the holder keeps
    /// what it holds across its installer's end, and reads a reading end of the gate that the
    /// case opened at the writer's descriptor 3. Behind the installer's reaped end that read
    /// finds a writing end of the gate still held, the holder's, and the writer has not ended.
    /// The case closes its end of the gate behind that read. The holder ends once the case
    /// continues it, and the writer behind it.
    ///
    /// Behind the writer's end the killed installer's one staging directory stands, and its
    /// file `executable` is empty: the writer copied nothing at the gate's end.
    fn ends_without_its_installer(case: &str, arm: &str) {
        waitable().expect("the installer can be waited for");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", case, "--nocapture", "--test-threads", "1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Start::named(&mut command, BESIDE_AT, arm);
        let marker = start.place().join("beside");
        let mut installer = Installer(command.spawn().expect("the test executable starts"));
        // `Child::wait` would close the input, and with it end the program of the arm `started`.
        let input = installer.0.stdin.take().expect("the input is piped");
        let begun = Instant::now();
        while !marker.exists() {
            let ended = installer.0.try_wait().expect("the installer is waited for");
            assert_eq!(ended, None, "the installer ended ahead of its step");
            assert!(begun.elapsed() < RESTART, "the installer reached no step");
            std::thread::sleep(Duration::from_millis(10));
        }
        let staged = b"> executable";
        let writes = |argv: &[u8]| argv.windows(staged.len()).any(|at| at == staged);
        let (writers, others): (Vec<_>, Vec<_>) = children(installer.0.id())
            .into_iter()
            .partition(|(_, argv)| writes(argv));
        assert_eq!(
            (writers.len(), others.len()),
            (1, usize::from(arm != "alone")),
            "{writers:?} {others:?}"
        );
        // The installer reaps no child inside its step, so each id names its child alone.
        let pinned = |(stat, _): &(Stat, Vec<u8>)| {
            let pinned = Pinned::unreaped(u32::try_from(stat.pid).expect("an id is positive"));
            assert!(pinned.wrote(stat).expect("the child's record is read"));
            pinned
        };
        let writer = pinned(&writers[0]);
        let other = others.first().map(pinned);
        let held = (arm == "forked").then(|| {
            let gate = File::options()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(format!("/proc/{}/fd/3", writer.pid))
                .expect("the gate opens at the writer's descriptor 3");
            let holder = other.as_ref().expect("the holder is pinned");
            let stopped = holder.signal(libc::SIGSTOP);
            assert!(stopped.expect("the holder is signalled"), "the holder runs");
            gate
        });
        installer.0.kill().expect("the installer takes SIGKILL");
        let reaped = installer.0.wait().expect("the installer is reaped");
        assert_eq!(reaped.signal(), Some(libc::SIGKILL));
        if let Some(mut gate) = held {
            let read = gate.read(&mut [0]).map_err(|error| error.kind());
            // The case's own end of the gate closes here, ahead of the holder's end and of the
            // count of what the installer left.
            drop(gate);
            assert_eq!(
                read,
                Err(io::ErrorKind::WouldBlock),
                "the holder holds a writing end of the gate behind its installer's end"
            );
            assert!(
                !writer.ended(),
                "the writer does not end ahead of the holder"
            );
            let holder = other.as_ref().expect("the holder is pinned");
            let continued = holder.signal(libc::SIGCONT);
            assert!(
                continued.expect("the holder is signalled"),
                "the holder stood"
            );
        }
        let killed = Instant::now();
        while !writer.ended() {
            let waited = killed.elapsed();
            assert!(waited < ORPHAN, "the writer runs on behind its installer");
            std::thread::sleep(Duration::from_millis(2));
        }
        if arm == "started" {
            let other = other.as_ref().expect("the program is pinned");
            assert!(!other.ended(), "the program runs on at the writer's end");
        }
        let staged = |entry: &fs::DirEntry| {
            let name = entry.file_name();
            name.to_string_lossy().starts_with(".stand-in-")
        };
        let left = fs::read_dir(start.place()).expect("the place is read");
        let left: Vec<_> = left.filter_map(Result::ok).filter(staged).collect();
        assert_eq!(left.len(), 1, "one staging directory stays: {left:?}");
        let copied = fs::read(left[0].path().join("executable"));
        assert_eq!(
            copied.expect("the staged file stands"),
            b"",
            "the writer copied nothing at the gate's end"
        );
        drop(input);
        assert!(start.taken(), "the installer claimed its token");
    }

    #[test]
    fn a_writer_waiting_at_its_open_ends_once_its_installer_alone_is_killed() {
        const CASE: &str = "restart::writer::cases::a_writer_waiting_at_its_open_ends_once_its_installer_alone_is_killed";
        match started_again(BESIDE_AT) {
            Some(place) => waits_beside(&place),
            None => ends_without_its_installer(CASE, "alone"),
        }
    }

    /// The installer's pipe ends are closed in a program the installer starts, so the program
    /// holds no copy of the gate's writing end and the writer's end does not wait for it.
    #[test]
    fn a_writer_waiting_at_its_open_ends_while_a_program_its_killed_installer_started_runs_on() {
        const CASE: &str = "restart::writer::cases::a_writer_waiting_at_its_open_ends_while_a_program_its_killed_installer_started_runs_on";
        match started_again(BESIDE_AT) {
            Some(place) => waits_beside(&place),
            None => ends_without_its_installer(CASE, "started"),
        }
    }

    /// A holder keeps its copy of the gate's writing end until its own end, which its release
    /// pipe brings with the installer's, so the writer ends behind the holder and not ahead of
    /// it.
    #[test]
    fn a_writer_waiting_at_its_open_ends_behind_a_holder_its_killed_installer_forked() {
        const CASE: &str = "restart::writer::cases::a_writer_waiting_at_its_open_ends_behind_a_holder_its_killed_installer_forked";
        match started_again(BESIDE_AT) {
            Some(place) => waits_beside(&place),
            None => ends_without_its_installer(CASE, "forked"),
        }
    }

    const CLOSED: &str =
        "restart::writer::cases::a_process_with_two_standard_descriptors_closed_writes_a_stand_in";
    const CLOSED_AT: &str = "KESTRIKE_TOOLS_WRITER_CLOSED";

    /// An install holds in a process whose standard input and standard error are closed. The
    /// staging directory's first descriptor is then 2, the number the writer's start gives to
    /// the writer's standard error ahead of its change of directory. The case rejects a stage
    /// that names its directory to the writer by such a number. The restarted process puts its
    /// standard error back ahead of its assertions.
    ///
    /// The gate of `install_beside` stands above those numbers as well. The step writes a line
    /// to descriptor 2, and the writer here exits with status 9 where its read at the gate gives
    /// it a line that is not empty: it stays at the gate until the step returns and copies
    /// behind the installer's byte.
    #[test]
    fn a_process_with_two_standard_descriptors_closed_writes_a_stand_in() {
        let Some(place) = started_again(CLOSED_AT) else {
            return restarted(CLOSED, CLOSED_AT, "closed", &[]);
        };
        let file = place.join("stand-in");
        let beside = place.join("beside");
        let reads = "set -C; umask 077; exec 3<&1 > executable; read go <&3 || exit 1; \
                     [ -z \"$go\" ] || exit 9; exec /bin/cat 3<&-";
        let error = io::stderr().as_fd().try_clone_to_owned();
        let error = error.expect("standard error is copied");
        // SAFETY: the restarted process runs this one case, and no other thread of it opens a
        // descriptor while 0 and 2 are closed.
        unsafe {
            libc::close(libc::STDIN_FILENO);
            libc::close(libc::STDERR_FILENO);
        }
        let installed = install(&file, TEXT.as_bytes(), 0o755, |_| {});
        let stayed = install_beside_with(&beside, TEXT.as_bytes(), 0o755, reads, LIMIT, || {
            let line = b"early\n";
            // SAFETY: `write` reads the bytes of `line`, which lives across the call, and
            // descriptor 2 is this process's to write to, open or closed.
            let _a_closed_descriptor_takes_no_line =
                unsafe { libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
        });
        // SAFETY: `error` is open, and 2 is this process's to give.
        let restored = unsafe { libc::dup2(error.as_raw_fd(), libc::STDERR_FILENO) };
        assert_eq!(restored, libc::STDERR_FILENO, "standard error is put back");
        installed.expect("the writer installs the file");
        written(&file);
        stayed.expect("a line to descriptor 2 leaves the writer at the gate");
        written(&beside);
        assert_eq!(fs::read_dir(&place).unwrap().count(), 2);
    }

    /// An install adds to the executable's count of forks what a start with a working directory
    /// and no hook adds, where a start behind an empty hook adds one.
    #[cfg(target_env = "gnu")]
    #[test]
    fn an_install_forks_as_a_start_with_no_hook_does() {
        const CASE: &str = "restart::writer::cases::an_install_forks_as_a_start_with_no_hook_does";
        const AT: &str = "KESTRIKE_TOOLS_WRITER_UNFORKED";
        let Some(place) = started_again(AT) else {
            return restarted(CASE, AT, "unforked", &[]);
        };
        let forks = |start: &mut dyn FnMut()| {
            let before = crate::FORKS.load(std::sync::atomic::Ordering::Relaxed);
            start();
            crate::FORKS.load(std::sync::atomic::Ordering::Relaxed) - before
        };
        let (mut plain, mut hooked) = (Command::new("/bin/true"), Command::new("/bin/true"));
        plain.current_dir(&place);
        // SAFETY: the hook runs nothing in the child.
        unsafe { hooked.pre_exec(|| Ok(())) };
        let unhooked = forks(&mut || assert!(plain.status().unwrap().success()));
        let behind = forks(&mut || assert!(hooked.status().unwrap().success()));
        let installed = forks(&mut || executable(&place.join("stand-in"), TEXT));
        assert_eq!((behind, installed), (1, unhooked));
        written(&place.join("stand-in"));
    }
}
